# Ferrum 0.2.14 — changelog

- **Fixed: closing could hang.** When WebView2 did not answer, Ferrum stayed running for ever. The process now ends after about 5 to 8 seconds.
- **Fixed: upgrades could keep the old search-index service.** The setup now waits for `ferrum-indexer.exe` and replaces it, and the service is running after the upgrade.
- **Security: ZIP library upgraded to 9.10.1.** A tampered entry in a password-protected ZIP is now detected and refused. Ferrum up to 0.2.13 was affected ([GHSA-8hxf-qr8p-62x4](https://github.com/advisories/GHSA-8hxf-qr8p-62x4)): an archive changed without the password could pass Test and be extracted. The two other advisories fixed by the same upgrade (GHSA-m665-v7pm-7grj, GHSA-q7v9-x93c-xqv3) were not exploitable in Ferrum.
- **Extraction size limit** now also covers password-protected ZIPs.
- **Office text preview:** the entry-count limit check now reads ZIP64 files the same way the ZIP library does.
