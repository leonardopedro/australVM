Good instinct — the InRelease files are byte-identical to upstream (hashes matched), so the signatures are the original Termux signatures. The warning was just this host missing Termux's public key. I'll extract that key from the mirrored termux-keyring package, verify the signatures with it, and re-run apt without trusted=yes.
+4 commands
Signed apt update now passes clean (no trusted=yes, no GPG warning). Publishing that public key at the mirror root too (2,458 B — still under the 10 GB cap) so non-Termux apt clients can bootstrap with it.
+1 command, 1 thought
Public GET of the .gpg file returns 403 (likely a Cloudflare extension block on the custom domain), while .deb/InRelease work. Testing the same key under a neutral filename apt accepts just as well.
+2 commands
Both key files are now publicly 200 (earlier 403 was transient propagation). Final end-to-end check: bootstrap apt trust using only the key downloaded from linux.airma.de.
+1 command
Fixed — and you were right: the signatures were valid all along. The mirror's InRelease files are byte-identical to upstream, so they carry Termux's original signatures; the earlier warning was just this test host missing Termux's public key (NO_PUBKEY 5A897D96E57CF20C).
What I did:
1. Extracted termux-autobuilds.gpg from the mirrored termux-keyring_3.15_all.deb — key CC72CF8BA7DBFA0182877D045A897D96E57CF20C (“Termux Releases (Termux automatic builds)”)
2. Verified both repos: gpg --verify → Good signature on termux-main and termux-root InRelease
3. Re-ran apt against https://linux.airma.de with signed-by=<that key> and no trusted=yes → update rc=0, no GPG warnings
4. Published the key at the mirror root for non-Termux apt clients (2,458 B each, still under the cap):
- https://linux.airma.de/termux/termux-autobuilds.gpg
- https://linux.airma.de/termux/termux-autobuilds-keyring
Remote total is now 3,171 objects / 9,999,779,694 bytes. I also bootstrapped trust using only the key downloaded from linux.airma.de — signed update passed.
For Termux devices nothing changes — the bootstrap already trusts this key, so plain sources work:
deb https://linux.airma.de/termux/termux-main stable main
deb https://linux.airma.de/termux/termux-root root stable
For generic Debian/Ubuntu apt, use signed-by= with the key above (verify its fingerprint CC72CF8B A7DBFA01 82877D04 5A897D96 E57CF20C against upstream Termux sources, since fetching the key from the mirror itself is circular trust).
Build · Muse Ember 1.1 (free) · 1m 27s · 428.4 tok/s
why  trusted=yes fails?
+1 thought
It doesn't actually fail to download — it fails to authenticate, and trusted=yes tells apt to ignore that failure.
What happened in the test:
- Without the Termux key installed: apt fetches InRelease, finds signature key 5A897D96E57CF20C missing from the local keyring, and reports NO_PUBKEY. Without trusted=yes, apt refuses to trust the Packages index (rc=100) — correctly, since anyone could substitute a fake index.
- With trusted=yes: apt still tries verification, logging the same W: GPG error, but proceeds anyway (rc=0). So packages download, but signature checking is effectively disabled — the very guarantee the signature provides is gone.
The signature itself was never invalid. With the correct key imported (via signed-by= in the test, or the bootstrap termux-keyring already on a Termux device), verification passes with no warnings and no trusted=yes needed.
Build · Muse Ember 1.1 (free) · 14.0s · 258.3 tok/s
where can a user download termux-keyring?
Checking the upstream sources so I give you exact, current URLs rather than guessing.
+2 commands, 2 tools
Three places, depending on the client:
1. On Termux (normal case) — it's preinstalled by the bootstrap, and updatable as a package:
apt install termux-keyring   # or: pkg install termux-keyring
This installs the keys to $PREFIX/share/termux-keyring/*.gpg, symlinked into $PREFIX/etc/apt/trusted.gpg.d/ — which is why Termux devices verify signatures with no extra setup.
2. As a .deb download (current version 3.15, from upstream Packages):
- Upstream: https://packages.termux.dev/apt/termux-main/pool/main/t/termux-keyring/termux-keyring_3.15_all.deb
- This mirror: https://linux.airma.de/termux/termux-main/pool/main/t/termux-keyring/termux-keyring_3.15_all.deb
3. As raw public-key files (for non-Termux apt clients using signed-by=):
- Upstream source in git: https://raw.githubusercontent.com/termux/termux-packages/master/packages/termux-keyring/termux-autobuilds.gpg (the repo-signing key, fingerprint CC72CF8BA7DBFA0182877D045A897D96E57CF20C — verified)
- This mirror: https://linux.airma.de/termux/termux-autobuilds.gpg
For any source, confirm the fingerprint above before trusting it — that's what ties the key to Termux's official repositories.
