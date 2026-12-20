# -*- coding: utf-8 -*-
"""Package the OpenStudio Android APKs (Rust native libs + Java layer: IME bridge, voice bridge,
home-screen widgets, in-app update installer bridge).

Usage:
    python build_apk.py                 # builds universal + arm64-v8a + armeabi-v7a
    python build_apk.py --only arm64-v8a

Outputs into dist/android (or $OPENSTUDIO_OUT):
    OpenStudio-<version>-universal.apk      (arm64-v8a + armeabi-v7a + x86_64)
    OpenStudio-<version>-arm64-v8a.apk
    OpenStudio-<version>-armeabi-v7a.apk

Environment:
    ANDROID_HOME / ANDROID_SDK_ROOT   Android SDK (build-tools, platforms/android.jar)
    JAVA_HOME                         JDK with javac/keytool
    OPENSTUDIO_KEYSTORE               optional signing keystore (default: android/debug.keystore,
                                      auto-generated when missing)
"""
import os, re, shutil, subprocess, sys, zipfile

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
PROJ = os.path.join(HERE, "OpenStudioMobile")
AND = os.path.join(PROJ, "android")
OUT = os.environ.get("OPENSTUDIO_OUT") or os.path.join(ROOT, "dist", "android")
MIN_API = "24"  # Android 7.0+

ABIS = {
    "arm64-v8a": ("aarch64-linux-android", "libopenstudio_mobile.so"),
    "armeabi-v7a": ("armv7-linux-androideabi", "libopenstudio_mobile.so"),
    "x86_64": ("x86_64-linux-android", "libopenstudio_mobile.so"),
}
VARIANTS = {
    "universal": ["arm64-v8a", "armeabi-v7a", "x86_64"],
    "arm64-v8a": ["arm64-v8a"],
    "armeabi-v7a": ["armeabi-v7a"],
}


def die(msg):
    print("ERROR:", msg)
    sys.exit(1)


def run(cmd, **kw):
    r = subprocess.run(cmd, capture_output=True, text=True, **kw)
    if r.returncode != 0:
        print("CMD FAILED:", " ".join(cmd))
        print(r.stdout[-2000:])
        print(r.stderr[-4000:])
        sys.exit(1)
    return r


def find_sdk():
    for k in ("ANDROID_HOME", "ANDROID_SDK_ROOT"):
        v = os.environ.get(k)
        if v and os.path.isdir(v):
            return v
    for c in (
        os.path.expanduser("~/AppData/Local/Android/Sdk"),
        os.path.expanduser("~/Android/Sdk"),
        "/usr/local/lib/android/sdk",
    ):
        if os.path.isdir(c):
            return c
    die("Android SDK not found - set ANDROID_HOME")


def find_jdk_bin():
    jh = os.environ.get("JAVA_HOME")
    if jh:
        b = os.path.join(jh, "bin")
        if os.path.isdir(b):
            return b
    exe = shutil.which("javac") or shutil.which("javac.exe")
    if exe:
        return os.path.dirname(exe)
    die("JDK not found - set JAVA_HOME")


def find_build_tools(sdk):
    bt = os.path.join(sdk, "build-tools")
    if not os.path.isdir(bt):
        die("build-tools missing in SDK")
    vers = sorted(os.listdir(bt), key=lambda s: [int(x) if x.isdigit() else 0 for x in re.split(r"[.-]", s)])
    for want in ("37.0.0", vers[-1] if vers else ""):
        p = os.path.join(bt, want)
        if want and os.path.isdir(p):
            return p
    die("no build-tools installed")


def find_platform(sdk):
    pf = os.path.join(sdk, "platforms")
    cands = []
    if os.path.isdir(pf):
        cands = sorted(os.listdir(pf), reverse=True)
    for want in ("android-35",) + tuple(cands):
        p = os.path.join(pf, want, "android.jar")
        if os.path.isfile(p):
            return p
    die("android.jar not found in SDK platforms")


def win_tool(bt, name):
    cands = [name + ".exe", name + ".bat", name + ".cmd", name] if os.name == "nt" else [name]
    for c in cands:
        p = os.path.join(bt, c)
        if os.path.exists(p):
            return p
    return os.path.join(bt, name)


def main():
    only = None
    if "--only" in sys.argv:
        only = sys.argv[sys.argv.index("--only") + 1]
    variants = list(VARIANTS.keys()) if not only else [only]
    for v in variants:
        if v not in VARIANTS:
            die(f"unknown variant {v} (use {', '.join(VARIANTS)})")

    manifest = open(os.path.join(AND, "AndroidManifest.xml"), encoding="utf-8").read()
    VERSION = re.search(r'android:versionName="([^"]+)"', manifest).group(1)
    VERSION_CODE = re.search(r'android:versionCode="(\d+)"', manifest).group(1)
    print(f"OpenStudio Android {VERSION} ({VERSION_CODE})")

    sdk = find_sdk()
    jdk = find_jdk_bin()
    bt = find_build_tools(sdk)
    android_jar = find_platform(sdk)
    aapt2 = win_tool(bt, "aapt2")
    zipalign = win_tool(bt, "zipalign")
    d8 = win_tool(bt, "d8")
    apksigner = win_tool(bt, "apksigner")

    os.makedirs(OUT, exist_ok=True)
    ks = os.environ.get("OPENSTUDIO_KEYSTORE") or os.path.join(HERE, "debug.keystore")
    if not os.path.exists(ks):
        run([
            win_tool(jdk, "keytool"), "-genkeypair", "-keystore", ks, "-alias", "openstudio",
            "-keyalg", "RSA", "-keysize", "2048", "-validity", "10000",
            "-storepass", "android", "-keypass", "android",
            "-dname", "CN=OpenStudio, O=Xoventic, C=US",
        ])

    # 1) resources: compile + link (also generates R.java used by the widgets / bridge classes)
    gen_dir = os.path.join(AND, "gen")
    classes_dir = os.path.join(AND, "classes")
    dex_dir = os.path.join(AND, "dex")
    for d in (gen_dir, classes_dir, dex_dir):
        shutil.rmtree(d, ignore_errors=True)
        os.makedirs(d, exist_ok=True)

    compiled = os.path.join(AND, "res.zip")
    run([aapt2, "compile", "--dir", os.path.join(AND, "res"), "-o", compiled])
    base_apk = os.path.join(AND, "base.apk")
    run([
        aapt2, "link", "-o", base_apk, "-I", android_jar,
        "--manifest", os.path.join(AND, "AndroidManifest.xml"),
        "--min-sdk-version", MIN_API, "--target-sdk-version", "34",
        "--version-code", VERSION_CODE, "--version-name", VERSION,
        "--java", gen_dir,
        "-R", compiled, "--auto-add-overlay",
    ])

    # 2) Java layer (JNI bridge + widgets + generated R) -> classes.dex
    java_files = []
    for root_dir in (os.path.join(AND, "java"), gen_dir):
        for root, _dirs, files in os.walk(root_dir):
            for f in files:
                if f.endswith(".java"):
                    java_files.append(os.path.join(root, f))
    run([
        win_tool(jdk, "javac"), "-source", "8", "-target", "8", "-encoding", "UTF-8", "-nowarn",
        "-classpath", android_jar, "-d", classes_dir,
    ] + java_files)
    class_files = []
    for root, _dirs, files in os.walk(classes_dir):
        for f in files:
            if f.endswith(".class"):
                class_files.append(os.path.join(root, f))
    run([d8, "--release", "--lib", android_jar, "--min-api", MIN_API, "--output", dex_dir] + class_files)
    classes_dex = os.path.join(dex_dir, "classes.dex")
    if not os.path.exists(classes_dex):
        die("d8 did not produce classes.dex")

    # 3) zip dex + native libs, align, sign (one APK per variant, sharing the compiled dex)
    for variant in variants:
        abis = VARIANTS[variant]
        libs = []
        for abi in abis:
            triple, libname = ABIS[abi]
            path = os.path.join(PROJ, "target", triple, "release", libname)
            if not os.path.exists(path):
                die(f"missing native lib for {abi}: {path} (build it with cargo first)")
            libs.append((abi, path))
        unsigned = os.path.join(AND, f"unsigned-{variant}.apk")
        with zipfile.ZipFile(base_apk, "r") as zin, zipfile.ZipFile(unsigned, "w", zipfile.ZIP_DEFLATED) as zout:
            for item in zin.infolist():
                zout.writestr(item, zin.read(item.filename))
            zout.write(classes_dex, "classes.dex")
            for abi, path in libs:
                zout.write(path, f"lib/{abi}/{os.path.basename(path)}")
        aligned = os.path.join(AND, f"aligned-{variant}.apk")
        run([zipalign, "-f", "4", unsigned, aligned])
        final = os.path.join(OUT, f"OpenStudio-{VERSION}-{variant}.apk")
        run([
            apksigner, "sign", "--ks", ks, "--ks-pass", "pass:android", "--key-pass", "pass:android",
            "--ks-key-alias", "openstudio", "--v4-signing-enabled", "false", "--out", final, aligned,
        ])
        run([apksigner, "verify", "--print-certs", final])
        print("APK:", final, round(os.path.getsize(final) / 1024 / 1024, 2), "MB", f"({'+'.join(abis)})")
        for tmp in (unsigned, aligned):
            try:
                os.remove(tmp)
            except OSError:
                pass


if __name__ == "__main__":
    main()
