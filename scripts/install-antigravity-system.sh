#!/usr/bin/env bash
# Install antigravity-cli system-wide from numtide/llm-agents.nix.
#
# Adapted to this machine's actual layout:
#   /etc/nixos/flake.nix          — flake inputs, hostname nix2
#   /etc/nixos/configuration.nix  — environment.systemPackages
# The flake outputs already use `... }@inputs`, but configuration.nix is a
# plain module, so the script also adds `specialArgs = { inherit inputs; };`
# and an `inputs` module argument. Without those two, the package reference
# below would not resolve.
#
# Run with sudo:
#   sudo bash scripts/install-antigravity-system.sh
set -euo pipefail

if [[ ${EUID} -ne 0 ]]; then
    echo "ERROR: run this script with sudo (root is required to edit /etc/nixos)." >&2
    exit 1
fi

FLAKE=/etc/nixos/flake.nix
CONF=/etc/nixos/configuration.nix
HOST=nix2
INPUT_LINE='    llm-agents.url = "github:numtide/llm-agents.nix";'
PKG_LINE='  inputs.llm-agents.packages.${pkgs.stdenv.hostPlatform.system}.antigravity-cli'

for f in "$FLAKE" "$CONF"; do
    [[ -f "$f" ]] || { echo "ERROR: $f not found" >&2; exit 1; }
    cp -a "$f" "${f}.bak.$(date +%Y%m%d%H%M%S)"
    echo "backed up $f"
done

PYFILE="$(mktemp)"
cat > "$PYFILE" <<'PY'
from pathlib import Path
import sys

flake = Path('/etc/nixos/flake.nix')
conf = Path('/etc/nixos/configuration.nix')

s = flake.read_text()
if 'llm-agents.url' not in s:
    marker = '  inputs = {\n'
    if marker not in s:
        sys.exit('flake.nix: no `inputs = {` block found')
    s = s.replace(marker,
                  marker + '    llm-agents.url = "github:numtide/llm-agents.nix";\n', 1)
if 'specialArgs = { inherit inputs; }' not in s:
    marker = '    nixosConfigurations.nix2 = nixpkgs.lib.nixosSystem {\n'
    if marker not in s:
        sys.exit('flake.nix: no nixosConfigurations.nix2 block found')
    s = s.replace(marker,
                  marker + '      specialArgs = { inherit inputs; };\n', 1)
flake.write_text(s)

c = conf.read_text()
if '{ config, pkgs, lib, ... }:' in c:
    c = c.replace('{ config, pkgs, lib, ... }:',
                  '{ config, pkgs, lib, inputs, ... }:', 1)
if 'nixpkgs.config.allowUnfree = true;' not in c:
    c = c.replace(' environment.systemPackages =',
                  ' nixpkgs.config.allowUnfree = true;\n\n environment.systemPackages =', 1)
if 'antigravity-cli' not in c:
    marker = ' environment.systemPackages = with pkgs; [\n'
    if marker not in c:
        sys.exit('configuration.nix: no environment.systemPackages list found')
    start = c.index(marker) + len(marker)
    end = c.index('\n  ];', start)
    line = ('  inputs.llm-agents.packages.${pkgs.stdenv.hostPlatform.system}'
            '.antigravity-cli\n')
    c = c[:start] + line + c[start:]
conf.write_text(c)
print('flake.nix and configuration.nix patched')
PY

if command -v python3 >/dev/null 2>&1; then
    python3 "$PYFILE"
else
    # NixOS hosts commonly have no host python3; fetch it from the store.
    nix-shell -p python3 --run "python3 $PYFILE"
fi
rm -f "$PYFILE"

echo "== validating flake =="
cd /etc/nixos
nix flake show --no-write-lock-file >/dev/null

echo "== updating the llm-agents input =="
nix flake update llm-agents

echo "== rebuilding ${HOST} =="
nixos-rebuild switch --flake "/etc/nixos#${HOST}"

echo "== verifying =="
if [[ -x /run/current-system/sw/bin/agy ]]; then
    /run/current-system/sw/bin/agy --version
    echo "OK: agy installed system-wide at /run/current-system/sw/bin/agy"
else
    echo "ERROR: agy not present in the new system profile" >&2
    exit 1
fi
