#!/bin/bash
# gate.sh <run name>: the release gate (step 46) on the Mac and Zorin side by side, each on its running test master
# (data dir dev.jagnar.desktop.source). Scratch projects go to ~/qc-scratch/gate-runs/<run name> on each machine.
# Prints both machines' GATE lines; the full reports stay in gate-report.json in each run folder.
set -e
name="${1:?usage: gate.sh <run name>}"
here="$(cd "$(dirname "$0")" && pwd)"
mac_data="$HOME/Library/Application Support/dev.jagnar.desktop.source"
ssh zorin 'rm -rf ~/qc-scratch/gate && mkdir -p ~/qc-scratch/gate'
scp -q -r "$here"/g* "$here"/gate.py zorin:qc-scratch/gate/
python3 -I "$here/gate.py" "$mac_data" "$HOME/qc-scratch/gate-runs/$name" > "/tmp/gate-mac-$name.out" 2>&1 &
mac=$!
ssh zorin "python3 -I ~/qc-scratch/gate/gate.py ~/.local/share/dev.jagnar.desktop.source ~/qc-scratch/gate-runs/$name" \
  > "/tmp/gate-zorin-$name.out" 2>&1 &
zor=$!
wait $mac || true
wait $zor || true
echo "== Mac"; grep '^GATE' "/tmp/gate-mac-$name.out" || tail -5 "/tmp/gate-mac-$name.out"
echo "== Zorin"; grep '^GATE' "/tmp/gate-zorin-$name.out" || tail -5 "/tmp/gate-zorin-$name.out"
