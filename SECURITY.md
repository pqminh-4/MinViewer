# Security Policy

## Supported Versions

Security updates and signed releases are provided for the latest minor release line of **MinViewer**:

| Version | Supported |
| :--- | :---: |
| `0.6.x` | ✅ |
| `< 0.6.0` | ❌ |

## Reporting a Vulnerability

Because **MinViewer** is a remote desktop application, please **do not** report security vulnerabilities through public GitHub issues.

1. Use **GitHub Private Vulnerability Reporting**:
   [Report a vulnerability](https://github.com/pqminh-4/MinViewer/security/advisories/new)
2. Include as much detail as possible:
   - Affected version and Windows build (`winver`)
   - Clear reproduction steps or proof-of-concept
   - Impact assessment (e.g., authentication bypass, privilege escalation, file-transfer sandbox escape, updater integrity)

### Response Timeline

- **Acknowledgement:** within **72 hours**
- **Triage & fix plan:** within **7 days** for confirmed vulnerabilities
- **Coordinated disclosure:** once a patched release is published via GitHub Actions and verified

## Security Architecture Overview

MinViewer is designed with defense-in-depth for peer-to-peer remote support without central servers:

- **End-to-End Encrypted Transport & Zero-Knowledge Auth (`mv-protocol`, `mv-net`):**
  - Peer connections run over **QUIC TLS 1.3** (`iroh`).
  - Passwords are authenticated mutually using **SPAKE2 (RFC 9382 on Ristretto255)** bound to the TLS channel keying material—neither peer transmits plaintext passwords over the wire.
  - Optional DHT rendezvous records use `Argon2id` key derivation and `ChaCha20-Poly1305` authenticated encryption.
- **Explicit Host Consent & Local Secret Protection (`src-tauri`):**
  - Incoming remote sessions require explicit user approval on the Host unless **Unattended Access** is deliberately enabled by the user.
  - Unattended credentials are protected at rest with **Windows DPAPI** (`CryptProtectData` scoped to the local user).
  - Per-session permissions allow the Host to independently grant or revoke mouse/keyboard control, file transfer, clipboard sync, and audio streaming.
- **File Transfer Hardening (`mv-transfer`):**
  - Strict filename and path validation blocks path traversal (`..`), UNC/network paths, Windows reserved device names, forward-slash escapes, and sensitive application data directories (`AppData`).
  - Chunked transfers enforce shared size/entry limits and verify final integrity using **BLAKE3**.
- **Installer & Optional UAC Service Isolation (`mv-installer`, `mv-service`):**
  - The optional `MinViewerService` Windows service is installed only when explicitly selected by the user and communicates over a secured Windows Named Pipe with strict SDDL access control and caller verification.
  - The installer locks post-install launch targets in Rust and restricts embedded WebView2 navigation strictly to local bundled origins.
- **Verified Auto-Update & Reproducible Builds (`mv-updater`, `.github/workflows/release.yml`):**
  - Official releases are built from public source commits on GitHub-hosted `windows-latest` runners using commit-SHA-pinned GitHub Actions.
  - Update manifests (`latest.json`) are cryptographically signed with **Ed25519** and verified against exact **BLAKE3** hashes and byte lengths over HTTPS before installation.
  - Windows Authenticode code signing is configured for two-pass CI signing (inner binaries and outer installer) with manual maintainer approval. See the [Code signing policy & Privacy policy](README.md#code-signing-policy).

## Safe Usage Recommendations

- Never share your Partner ID and temporary session password publicly.
- Leave **Unattended Access** disabled unless required, and use a strong unique password when enabled.
- Only download MinViewer from official [GitHub Releases](https://github.com/pqminh-4/MinViewer/releases).
