# Security Policy

## Reporting a vulnerability

Please report security issues privately through GitHub's **Security → Report a vulnerability**
on https://github.com/mdc385/OpenStudio (or open a minimal issue asking for a private channel if
advisories are not enabled). Do not publish exploit details before a fix is released.

## Design notes

- **Nothing leaves your LAN.** The phone talks to the PC directly on port 8765 (discovered by UDP
  broadcast on 45678). Models generate locally with ComfyUI; the optional AI Studio helpers run
  only on the PC and are terminated right after each step.
- **No cloud service, no user accounts, no telemetry.**
- **No API keys or credentials** are stored in this repository. Optional AI Studio downloads are
  fetched anonymously from Hugging Face / GitHub.
- The PC↔phone API uses a shared local **pairing code** that is checked on every request. It is a
  LAN-only access gate, not a replacement for a secure home Wi-Fi network; do not expose port 8765
  to the internet.
- The NSFW content lock is a **local privacy screen** (content remains in your own files), not a
  cryptographic protection.
- Android release builds are signed with a debug-type key; the same key is required for in-place
  app updates. In CI the keystore is provided only through the `ANDROID_KEYSTORE_B64` repository
  secret and is never committed.

## Secrets in CI

Configure the following **GitHub Actions secrets** in the repository settings:

| Secret | Purpose |
|---|---|
| `ANDROID_KEYSTORE_B64` | Base64 of the Android signing keystore so CI builds can be installed over existing releases |

If `ANDROID_KEYSTORE_B64` is not configured, CI generates a throwaway debug keystore and the
resulting APKs will only be installable fresh (not as an in-place update).
