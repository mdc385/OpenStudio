# -*- coding: utf-8 -*-
"""Build + package the OpenStudio beta APK (Rust native lib + one tiny Java JNI bridge class)."""
import os, subprocess, sys, zipfile, shutil

SDK = r"D:\Android\sdk"
BT = os.path.join(SDK, "build-tools", "37.0.0")
ANDROID_JAR = os.path.join(SDK, "platforms", "android-35", "android.jar")
JDK_BIN = r"D:\Android\jdk\jdk-17.0.21.1+2\bin"
HERE = os.path.dirname(os.path.abspath(__file__))
PROJ = os.path.join(HERE, "OpenStudioMobile")
AND = os.path.join(PROJ, "android")
OUT = os.path.abspath(os.path.join(HERE, "..", "dist", "android"))
VERSION = "1.0.1"
VERSION_CODE = "8"
NAME = f"OpenStudio-{VERSION}.apk"
KS = os.path.join(HERE, "debug.keystore")

def run(cmd, **kw):
    r = subprocess.run(cmd, capture_output=True, text=True, **kw)
    if r.returncode != 0:
        print("CMD FAILED:", " ".join(cmd))
        print(r.stdout[-2000:])
        print(r.stderr[-3000:])
        sys.exit(1)
    return r

os.makedirs(OUT, exist_ok=True)
# 1. debug keystore (created once)
if not os.path.exists(KS):
    run([os.path.join(JDK_BIN, "keytool.exe"), "-genkeypair", "-keystore", KS, "-alias", "openstudio",
         "-keyalg", "RSA", "-keysize", "2048", "-validity", "10000", "-storepass", "android", "-keypass", "android",
         "-dname", "CN=OpenStudio, O=OpenStudio, C=US"])

# 1b. compile the Java JNI bridge (Bridge.java) -> classes.dex
java_src = os.path.join(AND, "java")
classes_dir = os.path.join(AND, "classes")
dex_dir = os.path.join(AND, "dex")
shutil.rmtree(classes_dir, ignore_errors=True)
shutil.rmtree(dex_dir, ignore_errors=True)
os.makedirs(classes_dir, exist_ok=True)
os.makedirs(dex_dir, exist_ok=True)
java_files = []
for root, _dirs, files in os.walk(java_src):
    for f in files:
        if f.endswith(".java"):
            java_files.append(os.path.join(root, f))
run([os.path.join(JDK_BIN, "javac.exe"), "-source", "8", "-target", "8", "-encoding", "UTF-8",
     "-classpath", ANDROID_JAR, "-d", classes_dir] + java_files)
class_files = []
for root, _dirs, files in os.walk(classes_dir):
    for f in files:
        if f.endswith(".class"):
            class_files.append(os.path.join(root, f))
run([os.path.join(BT, "d8.bat"), "--release", "--lib", ANDROID_JAR, "--min-api", "26",
     "--output", dex_dir] + class_files)
classes_dex = os.path.join(dex_dir, "classes.dex")
if not os.path.exists(classes_dex):
    print("d8 did not produce classes.dex")
    sys.exit(1)

# 2. aapt2 compile + link
compiled = os.path.join(AND, "res.zip")
run([os.path.join(BT, "aapt2.exe"), "compile", "--dir", os.path.join(AND, "res"), "-o", compiled])
base_apk = os.path.join(AND, "base.apk")
run([os.path.join(BT, "aapt2.exe"), "link", "-o", base_apk, "-I", ANDROID_JAR,
     "--manifest", os.path.join(AND, "AndroidManifest.xml"),
     "--min-sdk-version", "26", "--target-sdk-version", "34",
     "--version-code", VERSION_CODE, "--version-name", VERSION,
     "-R", compiled, "--auto-add-overlay"])

# 3. add classes.dex + native libs
libs = [
    ("arm64-v8a", os.path.join(PROJ, "target", "aarch64-linux-android", "release", "libopenstudio_mobile.so")),
    ("x86_64", os.path.join(PROJ, "target", "x86_64-linux-android", "release", "libopenstudio_mobile.so")),
]
for abi, path in libs:
    if not os.path.exists(path):
        print("missing native lib:", path)
        sys.exit(1)
unsigned = os.path.join(AND, "unsigned.apk")
with zipfile.ZipFile(base_apk, "r") as zin, zipfile.ZipFile(unsigned, "w", zipfile.ZIP_DEFLATED) as zout:
    for item in zin.infolist():
        data = zin.read(item.filename)
        zout.writestr(item, data)
    zout.write(classes_dex, "classes.dex")
    for abi, path in libs:
        zout.write(path, f"lib/{abi}/libopenstudio_mobile.so")

# 4. zipalign + sign
aligned = os.path.join(AND, "aligned.apk")
run([os.path.join(BT, "zipalign.exe"), "-f", "4", unsigned, aligned])
final = os.path.join(OUT, NAME)
run([os.path.join(BT, "apksigner.bat"), "sign", "--ks", KS, "--ks-pass", "pass:android", "--key-pass", "pass:android",
     "--ks-key-alias", "openstudio", "--out", final, aligned])
run([os.path.join(BT, "apksigner.bat"), "verify", "--print-certs", final])
print("APK:", final, round(os.path.getsize(final) / 1024 / 1024, 2), "MB")
