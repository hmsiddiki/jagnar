#!/bin/bash
# Makes a scratch project from a bank plan: make.sh <plan folder name> <new project folder>
# The folder gets the plan's seed files and PLAN.md, as a git repository with one commit "start".
# Works in bash on macOS, Linux and Git Bash on Windows.
set -e
here="$(cd "$(dirname "$0")" && pwd)"
plan="$here/$1"
dest="$2"
[ -f "$plan/PLAN.md" ] || { echo "no plan $1"; exit 1; }
[ -n "$dest" ] || { echo "usage: make.sh <plan> <folder>"; exit 1; }
[ -e "$dest" ] && { echo "$dest exists already"; exit 1; }
mkdir -p "$dest"
[ -d "$plan/seed" ] && cp -R "$plan/seed/." "$dest/"
cp "$plan/PLAN.md" "$dest/PLAN.md"
cd "$dest"
git init -q
git add -A
git -c user.name="Bank Test" -c user.email="bank@test.invalid" commit -qm start
echo "made $dest from $1"
