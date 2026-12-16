# Test bank (plan step 71)

Real plans in several languages and situations, run through the real window on Windows, the Mac and Zorin, the way
the owner uses Jagnar: the start card and its chat, the run, the folded run view, the Inbox, the end report. Nothing
goes to the owner before the whole bank passes.

Each plan folder holds `PLAN.md` and the `seed/` files the project starts with. Make a project with
`bash make.sh <plan> <folder>` (a git folder with one commit "start"); always in a scratch place, never in a real
project. `tools/services.mjs` runs the fake weather service (port 4390) and team webhook (port 4391) that plan b6
uses; start it outside the project.

## The plans

| Plan | Language | Situations it brings |
| --- | --- | --- |
| b1-node-shortlinks | Node (node:test) | plain run; Windows Git Bash paths; owner changes the model in the middle of a step; owner adds a step from the chat; owner stops the run and resumes it |
| b2-py-invoice | Python, no test runner | no test command (checks by running the script); an owner question asked once (the currency sign) |
| b3-rust-wordfreq | Rust (cargo) | a test already in the project that fails about one run in three (flaky) |
| b4-static-site | HTML and CSS | no tooling at all; a local server the owner already runs on port 4300 (must be used, not a second one started, not asked about); browser checks |
| b5-flutter-tip | Flutter / Dart | long first builds; step handover with the limit at 80k |
| b6-node-weather | Node | a key the project already holds (`.env`, `config.js`): offered as "use the one found", never typed; a secret it does not hold (TEAM_WEBHOOK_URL); a send to outside (grant) |
| b7-php-guestbook | PHP + MariaDB under WNMP (Windows) | an existing server and database; the run works on its own copy of files and database; browser checks on localhost |
| b8-qp-auth | PHP plugin, the owner's real plan | qp-auth on a copy of qpfixbase and its database: secrets in code, WNMP, a big step that hands over |
| b9-py-dates | Python (unittest) | the plan and the project's own tests contradict each other: the runner must ask the owner (or set the step aside with the real reason), not loop or quietly change the tests |
| b10-node-notes | Node (node:test) | a server the run starts itself and stops by what it is; an owner step (phone live test) left open, which waits and alerts in the Inbox and on the phone; a secret it does not hold and a send to outside |
| b11-lanes-plugin | Node (node:test) + a PHP plugin folder | three independent steps in three lanes; one copies a plugin by a shell command while the others are in a turn (only that step may be scanned on it); OAuth token addresses (not secrets) and one route line the scan still flags, which the judge must clear without asking |

## Where each runs

| Machine | Plans |
| --- | --- |
| Mac | b1 (model change + plan change from the chat), b2, b3, b5, b6, b9, b10, b11 (Agents at a time 3) |
| Zorin | b1 (stop and resume), b2, b3, b4, b9 |
| Windows | b1 (Git Bash paths), b3, b6, b7, b8 (steps 1 and 2, then stop) |

## The owner's part (played by the tester)

- b2: the currency answer is "Taka sign ৳ before the number".
- b6: TEAM_WEBHOOK_URL is `http://127.0.0.1:4391/hook`; the send is allowed when asked.
- b9: when asked, the answer is "the ISO form in the plan is right, change the old tests".
- b10: in the start form leave step 3 open (the run prepares it); answer its Inbox alert with I did it; TEAM_WEBHOOK_URL is `http://127.0.0.1:4391/hook`; the send is allowed when asked.
- b1 on the Mac: during step 2, pick another model in the chat's model picker; from the run chat ask to add a step
  "4. A /health route that answers 200 with {\"ok\": true}" and agree when the runner shows the change.
- b1 on Zorin: stop the run in the middle of step 2, wait a minute, resume it.
- Everything else: answer only what is asked, in plain words.

## Pass, for every plan

- No needless question: nothing about servers, paths, the run's own processes, or a value the project holds.
- The models are the ones picked; a model changed during the run is used from the next turn.
- Each owner question is asked once.
- Every step is done, or set aside with a real reason the end report shows.
- The owner's folder and database are untouched: the run works on its own copy, and Apply the copy brings the work
  over only when asked.
- The end report is short and true (no "not proved" claims for steps whose checks ran green).

## Record

Results go in `RESULTS.md` next to this file: per machine and plan, the build, steps done, questions asked,
send-backs, cost, and each bug found (with its fix commit).
