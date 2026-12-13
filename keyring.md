# Termux packages from the linux.airma.de mirror

The mirror serves the Termux repositories at their upstream contents: the
`InRelease` files under `https://linux.airma.de/termux/` are byte-identical to
the ones at `https://packages.termux.dev`, so they carry Termux's own
signatures and need Termux's public key — not a mirror-specific one.

That key is `termux-autobuilds.gpg`, the repository-signing key kept in the
`termux-packages` tree. Take it from that GitHub source rather than from the
mirror: a key downloaded from the same host as the packages proves nothing
about the host. The mirror also publishes a copy at
`https://linux.airma.de/termux/termux-autobuilds.gpg`, which is convenient for
a quick `signed-by=` on a host that already trusts the mirror, but it is a
convenience copy, not the anchor.

- Key: **Termux Releases (Termux automatic builds)**
- Fingerprint: `CC72CF8B A7DBFA01 82877D04 5A897D96 E57CF20C`
- GitHub: `https://raw.githubusercontent.com/termux/termux-packages/master/packages/termux-keyring/termux-autobuilds.gpg`

## Install the key from GitHub

```bash
sudo install -d -m 0755 /etc/apt/keyrings
sudo curl -fsSL -o /etc/apt/keyrings/termux-autobuilds.gpg \
  https://raw.githubusercontent.com/termux/termux-packages/master/packages/termux-keyring/termux-autobuilds.gpg
gpg --show-keys --with-fingerprint /etc/apt/keyrings/termux-autobuilds.gpg
```

The second command must print the fingerprint above. If it prints anything
else, stop: the file is not Termux's signing key and every `InRelease` it would
validate could be forged.

## Point apt at the mirror

```bash
sudo tee /etc/apt/sources.list.d/termux.sources.list >/dev/null <<'EOF'
deb [signed-by=/etc/apt/keyrings/termux-autobuilds.gpg] https://linux.airma.de/termux/termux-main stable main
deb [signed-by=/etc/apt/keyrings/termux-autobuilds.gpg] https://linux.airma.de/termux/termux-root root stable
EOF
sudo apt update
```

`signed-by=` scopes the key to these two entries, so it cannot vouch for any
other repository on the host. `apt update` must finish without `NO_PUBKEY
5A897D96E57CF20C` and without `trusted=yes`; both mean the key did not take.

A `404` while fetching `main/binary-<arch>/Packages` is a different failure: the
signature was never consulted because the index is not on the host at all. Check
the two halves separately, since they fail with different messages and are
fixed by different people —

```bash
curl -o /dev/null -w '%{http_code}\n' \
  https://linux.airma.de/termux/termux-main/dists/stable/InRelease
curl -o /dev/null -w '%{http_code}\n' \
  https://linux.airma.de/termux/termux-main/dists/stable/main/binary-aarch64/Packages
```

Check that the signatures really come from that key:

```bash
curl -fsSL -o /tmp/termux-main-InRelease \
  https://linux.airma.de/termux/termux-main/dists/stable/InRelease
gpgv --keyring /etc/apt/keyrings/termux-autobuilds.gpg /tmp/termux-main-InRelease
```

`gpgv` reporting `Good signature from "Termux Releases (Termux automatic
builds)"` is the same check apt performs, run by hand. Verified against both
repositories (`termux-main` and `termux-root`) with the GitHub copy of the key:
both `InRelease` files carry a good signature from this key.

## Install a package

```bash
apt-get download hello            # fetches from linux.airma.de, verified by the key above
sudo apt install <package>
```

Nothing is rewritten per package: the `Filename:` fields of the mirrored
`Packages` index name the mirror's own `pool/` paths, and those are served (for
example `termux-main/pool/main/t/termux-keyring/termux-keyring_3.15_all.deb`
returns 200).

## Why `trusted=yes` is not the fix

Without the key, apt fetches `InRelease`, finds signature key
`5A897D96E57CF20C` missing from the local keyring and stops with `NO_PUBKEY` and
exit 100 — correctly, since an unsigned index could be anything. With
`trusted=yes` apt still logs the same `W: GPG error` and then proceeds: the
packages download, but the signature check that ties them to Termux is switched
off, which is the whole guarantee. The signature was never invalid; the host was
missing the key.

## On a Termux device

Nothing here is needed: the Termux bootstrap already installs this key (via
`termux-keyring`, unpacked to `$PREFIX/share/termux-keyring/*.gpg` and linked
into `$PREFIX/etc/apt/trusted.gpg.d/`), so the plain sources verify with no
extra setup:

```
deb https://linux.airma.de/termux/termux-main stable main
deb https://linux.airma.de/termux/termux-root root stable
```

To check or refresh that key on a device, either reinstall the package from
upstream (`apt install termux-keyring`, currently 3.15) or compare
`$PREFIX/etc/apt/trusted.gpg.d/termux-autobuilds.gpg` against the GitHub file
above by fingerprint.
