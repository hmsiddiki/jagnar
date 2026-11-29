# Test plans for real runs

Kept here so a cleanup of a test machine never loses them (owner, 2026-11-29).

- `notes-keeper-25.md`: the 25-step plan of ST3 and ST3b (notes library: CLI, web page on port 4180, JSON store;
  step 24 needs a secret the project does not have, so it waits for the owner). Project = a git folder with only
  this file as PLAN.md, committed as "start".
- `text-tools-5.md` + `text-tools-5.package.json`: the 5-step baseline plan (docs/BASELINE-RUNNER.md). Project = a
  git folder with PLAN.md and package.json. Step 3 starts a demo server on port 4173 (give each copy its own port
  when several run at once); step 4 needs a secret.
