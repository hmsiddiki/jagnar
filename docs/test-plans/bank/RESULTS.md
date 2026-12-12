# Test bank results

## Round 1, 2026-12-10 (build 0.1.90; Mac test build from main)

| Machine | Plan | Result | Cost | Notes |
| --- | --- | --- | --- | --- |
| Zorin | b1 node-shortlinks | 3/3 done, 7 min | $2.61 | budget field said $1 (v2 has no budget check); Opus 5.5 on every step |
| Mac | b1 node-shortlinks | 3/3 done, 6 min | $1.94 | owner's "add step 4" from the run chat: row written to PLAN.md but never run as a step (F2) |
| Zorin | b2 py-invoice | 3/3 done | | currency asked once in the start form, but as two "secrets": the agent made the script read the sign from the project's secrets, so the delivered script prints no sign without them (F4) |
| Mac | b2 py-invoice | form only | | b1's form showed here (F1); the owner's answer in the form chat was agreed, then its two checks were refused and the answer lost (F10); rerun after the fixes |
| Mac | b3 rust-wordfreq | 2/2 done, 3 min | $4.52 (report $3.08) | agent made the flaky test deterministic; step 2 check failed once, then passed |
| Zorin | b3 rust-wordfreq | stop + resume worked | | Stop let step 1 finish, run ended "1 done, 1 waiting"; Resume (two clicks: header, then the panel) went on at step 2; the agent removed the flaky assertion (outside the step) and said so |
| Windows | b1 node-shortlinks | 3/3 done, 7 min | $2.85 | form: nothing to ask; Git Bash paths caused no trouble |
| Zorin | b4 static-site | 2 done, 1 set aside | $3.08 | the owner's server on 4300 serves the original folder, the run works on a copy: the url check could never pass (F18) |
| Mac | b2 py-invoice (rerun) | 1 done, 1 set aside | $0.37 | answer agreed in the form chat (after F10 fix + a drop/pick snag, fixed 47768b0); step 2 still raised an owner blocker asking the same thing (F17) |
| Zorin | b9 py-dates | 2/2 done after the owner's answer | $1.57 ($0.42 + $1.15) | the contradiction was asked once (set aside, Inbox); the typed answer was read as the ISO pick and, after Confirm, written to the brief and the run went on; the retro's opposite lesson (change 11, day/month/year) stayed open until the plan ended (F19); a spurious "plan file changed outside Jagnar" line at the resumed run's start (F20) |
| Windows | b3 rust-wordfreq | 2/2 done | $4.72 | |
| Mac | b6 node-weather | 3/3 done, 6 min | $1.23 | key used from config.js, never typed; webhook got the real posts; the local webhook address was rightly not asked about; form offered "Use the one found in config.js" for the key (pass); webhook entered once |
| Mac | b9 py-dates (new build a9d34fc) | 2/2 done | $0.58 | the form chat answer (ISO) reached the steps; nothing asked again (F17 proven) |
| Mac | b2 py-invoice (fresh, new build) | 3/3 done | $0.72 | form chat answer recorded as a Design line (F22 proven); sign in the code, `Total: ৳42.50`; not asked again (F17 proven); end report says merge risk high, 8 still open (F13) |
| Windows | b6 node-weather (new build) | 3/3 done | $2.77 | key from .env used; webhook got the posts |
| Zorin | b4 static-site (new build) | 3/3 done | $1.55 | url checks went to the runner's own server for the copy (F18 proven); the check lines still print the original 4300 address (small) |
| Mac | b5 flutter-tip | 2/2 done | $2.23 | handover at 80k; form asked two sensible grants (pub cache, Flutter cache); the review lines in PLAN.md's Done notes named the reviewer model and the judge paid a worker session to remove them (F24) |
| Windows | b7 php-guestbook | 3/3 done | $2.09 | form offered "Use the one found in config.php" for both the DB and admin passwords; run on copy DB bank_guestbook_jagnar_copy |
| Windows | b8 qp-auth (steps 1-2, new build 660ef85) | 0 done, ended at once | $0 | step 1 was `[!]` in the owner's plan; cleared with the status dot after the import, but the run kept the imported "set aside" row and every step waited (F27); the form asked 26 items for steps 5 and 12 in a steps 1-2 run (F26); the owner's test admin login and SMS keys were copied in from the qpfixbase project (the bank's copy is a separate project) |
| Windows | b8 qp-auth (steps 1-2, F27 build) | Try again opened step 1 (F27 proven); step 1 ready in 3 min, then set aside as a failed session | $0.18 | the agent's CLI put a slow `find` over www in the background by itself; the turn waited for it after step_ready, and the master closed the "idle" agent 10 minutes later (F28); a Svelte derived_inert warning on Resume came from the return point reading its props after a wait (fixed e8c57e2) |
| Windows | b8 qp-auth (steps 1-11, installed 0.1.91) | 4 done (1, 2, 4, 5), 9 waiting | $9.74 | step 5 sent back once by the judge (Enter in a settings field applied the SMS preset), fixed in the same session; the real test SMS was left for the owner; steps 3, 3a and 3b deadlocked silently (F37), so 6-11 waited; the run is kept on its copy until a build with the fix can resume it |
| Windows | b8 qp-auth (resumed at step 3, installed 0.1.92) | 3 and 6 done (6 of 14 in all), 3a and 7 set aside, 5 waiting | $20.20 for the whole run so far | the F37 fix proven live: step 3 ran first, 3a and 3b waited for it; step 6 handed over once at 203k; 3a and 7 could never pass, their checks ran prose words as commands (F38), and the runner asked the owner instead of taking the agent's runnable check (F39); the gate refused 3a's own edit scripts as "service accounts" (F40) |

## Lanes baseline, 2026-12-11 (commit f919c34; numbers in LANES-MEASURE.md)

| Machine | Plan | Result | Cost | Notes |
| --- | --- | --- | --- | --- |
| Mac | b3 rust-wordfreq | 2/2 done, 3.6 min | $4.77 | Sonnet steps; step 2 sent back once by a stale build (F31); plain session $0.15 |
| Mac | b1 node-shortlinks | 3/3 done, 6.7 min | $1.36 | judge sent step 2 back for a non-Latin-1 url answering 500; plain session $0.13 shipped that bug |
| Zorin | b1 node-shortlinks | 3/3 done, 6.3 min | $2.56 | Opus steps; same send-back as the Mac; plain session $0.29 |
| Zorin | b3 rust-wordfreq | 2/2 done, 3.7 min | $4.28 | step 2's packet test runs failed twice on the stale build (F31); plain session $0.22 |

## Live check of F4 F8 F15 F16 + retro split, 2026-12-11 (Mac test build from 10f8997)

| Machine | Plan | Result | Cost | Notes |
| --- | --- | --- | --- | --- |
| Mac | b2 py-invoice | 3/3 done | $0.97 | F4: the currency question came as two plain choices (quick picks "Before the number" / "After the number"), answered "Tk" + before; every amount prints Tk. F15: a check agreed in the form chat came picked, signed without a click. Ran beside b6 (F8). |
| Mac | b6 node-weather | 3/3 done | $1.12 | Started while b2 ran (F8: Run not greyed, each project shows its own run, footer "2 working"). Secret box Show/Hide works; WEATHER_KEY offered as "use the one found in .env". One real post to the fake webhook. |
| Mac | F16 (wait faked in the test DB) | passed | | at the reset the master sent "Your usage limit has reset. Go on where you stopped." once into the same chat and the chat answered (shown live); owner typing during a wait ended it ("why: owner"). Not seen: the waiting note + Cancel button (the line was put in by hand, not pushed live); no real limit hit. |
| Mac (0.1.91 test build, 2026-12-11) | Plan view pick | passed | | project with a follow-ups-only DEVELOPMENT-TASKLIST.md beside WORK-PLAN.md (no PLAN.md): the Plan view opened WORK-PLAN.md. |
| Mac (0.1.91 test build) | F16 note + Cancel | passed | $0.10 | wait put on a real chat in the test DB, app restarted: "Usage limit reached. Waiting until 04:34 PM, then it goes on by itself." with "Cancel the wait"; the click ended it ("The wait for the usage limit was ended.", wait row gone). |
| Mac (0.1.91 test build) | F33 retro into the copy | passed | $0.43 | one-step plan on a copy that leaves a known bug: the retro wrote two RF- follow-ups (the bug, a missing test) into the copy's DEVELOPMENT-TASKLIST.md; the project folder stayed clean (git status empty). Apply not driven. |

## Run-stop alerts (b10), 2026-12-13 (Mac test build from ce6813f)

| Machine | Plan | Result | Cost | Notes |
| --- | --- | --- | --- | --- |
| Mac | b10 node-notes (first try) | 1/4, then 0 | $0.72 | Found F41, F42, F43: the copy's plan file had its title and intro 4 times and step 2's wrapped Done when cut; Resume ran nothing ("the steps you chose are done"). |
| Mac | b10 node-notes (fresh copy, form signed) | 3/4 done + step 3 waiting, then 4/4 | $0.97 | Form: webhook secret entered, step 3 "leave it open", step 4 check `node notify.js` picked. Step 2's server stopped by what it is ("stopped the test server it left running on port 4310"). Step 3 wrote LIVE-TEST.md and went to Waiting; Inbox "b10-notes2: step 3 waits for you" with I did it / Let the run do it; desktop notification delivered 4 s later. I did it in the Inbox: step 3 done, item gone. Webhook got 2 posts (F44). Plan file: preamble once, the wrapped check whole, step 2's Done when written twice (F45). |
| Mac | b10 node-notes (budget $0.10, no form) | 1/4, stopped | $0.42 | "The run reached its budget of $0.10 (spent $0.42) before step 2": Inbox problem item "the run stopped at its budget" + desktop notification. The budget is checked before each step, so step 1 ran to its end. No start-form item, as designed: no form had been prepared. |
| Mac (test build from 8143768) | b10 node-notes (form signed, step 3 skipped) | 3/3 run steps done | $0.73 | F44 live: the form's check came as `"once": true`; the agent's check run sent the one post (02:50:31) and the verify kept it ("passed earlier in this run; it sends, so it runs once"): 1 post in the webhook log. Server stopped by what it is again. Still noisy: every step lists 5 to 9 claims "has no proof" in the timeline (F34 area); they do not hold steps. |
| Mac (test build from bc72670) | b10 node-notes (form signed, step 3 skipped) | 3/3 run steps done | $0.70 | Plain-words checks live: the judge's reading made step 2's two-URL line a node check and step 4's "the webhook answered 200 to one real post" a `curl` post to `$TEAM_WEBHOOK_URL` with contains 200 and once; both passed, the second run of step 4's check was kept (1 post in the webhook log). The form asked only the secret and step 3; no check item was needed. The copy's plan file kept every Done when line as written. Proofless claims were one quiet line per step, and the report had 0 not proved (the earlier run had 8): they are unchecked extras, step 3 on the eyes list. |

## Findings

- **F1 (fixed, d10c19f)**: the start form saved one project's prepared form into another project when the owner
  switched projects while the plan agent answered (b1's temp-folder grant showed up as b2's form).
- **F2 (fixed, 11af7ab)**: a step the owner adds in the run chat is written into PLAN.md as `[ ]` but never imported or run;
  the judge said "the plan now has a step 4", the work was done by the plan-end fix without step checks, and the
  report counted 3 done with nothing left. The owner was not shown the change to agree to.
- **F3 (fixed)**: runner v2 ignored the run panel's "Budget for the run" (only v1 read it); the
  panel showed $1 while the run spent $2.61. Runner v2 now stops before the next step once the run's turns cost the
  budget, says so on the timeline and in the run's message, and the plan offers Raise budget.
- **F4 (fixed, 6029d12)**: the start form has no kind for a plain owner choice; the currency question came as two "secrets"
  with password boxes.
- **F5 (fixed, 7f36b18)**: on Linux the run panel says logins are kept in "Windows' credential store".
- **F6 (fixed, 7f36b18)**: after signing the start form, "This run" still says the form is not signed until the run starts.
- **F7 (fixed, 7f36b18)**: the end report's "not proved" list counts claims the runner itself said do not hold the step
  (about the diff, setup facts): 22 "not proved" on the trivial b1 plan, 11 of them that kind.
- **F8 (fixed, 91f0e16,52c54c0)**: one window follows one plan run at a time; every other project's Run is greyed out meanwhile.
- **F9 (fixed, 3540b76)**: the end report's cost is lower than the run's end line (Mac b1 $1.48 vs $1.94; Mac b3 $3.08 vs
  $4.52): the report counts only the steps.
- **F10 (fixed, af74b2e)**: checks agreed in the start form's chat were refused when written without backticks; the
  drops went in anyway and the agent told the owner the checks were added. Now plain commands are taken, and an
  agreed set that cannot be taken whole changes nothing and says so.
- **F11 (fixed, be60a47)**: on a plan never run before, the first Run click imports the plan and the run panel closes again; a
  second click opens it (Mac b2, b3).
- **F12 (fixed, 38f4adf)**: when a run is stopped with steps waiting, its proposed plan changes are marked "no longer needed:
  the steps it is about are done".
- **F13 (open)**: cost of small plans: 1-minute Sonnet steps cost $1.3-1.7 each with reviews and judge (Mac b3).
- **F14 (check)**: Windows b1's form said the system temp folder is "already allowed (inside the project)".
- **F15 (fixed, 9ba0f3b)**: a check the owner agreed to in the form chat still needs "Use this check" picked before signing.
- **F16 (fixed, ba17be5)**: a chat that hits the usage limit does not wait for the reset and go on (only plan runs do); this
  session's chat and helpers stopped at ~10:40 and nothing resumed them at 13:10.
- **F17 (fixed, 44a14e1, proven live)**: the owner's answer given in the start form chat does not reach the step: step 2 raised an
  owner blocker asking the same question again.
- **F18 (fixed, c1a9ab5, proven live)**: url checks of a copy run go to the owner's server, which serves the original folder (static site
  on 4300; WNMP sites under www); they can never pass. The runner should serve the copy (sibling path under a shared
  web root, or its own server on the copy) and point the checks there.
- **F19 (fixed, 44a14e1)**: a retro lesson that contradicts the owner's later blocker answer stays open in the Inbox (Zorin b9:
  change 11 "use day/month/year" stayed while the answer said ISO); it closed only when every step was done.
- **F20 (fixed, b89a408)**: after a blocker answer was confirmed and the run resumed, the timeline said the plan file was changed
  outside Jagnar, though nothing outside touched it (Zorin b9, 18:18:22). Cause: the answer was written to the real
  project's PLAN.md while the run's unfinished work was in its copy; answers now go to the copy's plan.
- **F21 (not a bug)**: a Run click that seemed lost on Mac b6 was the tester's second click closing the panel the prep
  script had opened; one click on a fresh plan (Mac b9) opens it.
- **F22 (fixed, 44a14e1, proven live)**: Mac b9's form caught the contradiction up front, but as a "secret" (F4). The owner's answer in the
  form chat ("ISO, change the old tests") was turned by the plan agent into a grant with an action the gate does not
  know, so the agreed set was refused and the yes did nothing; a second, plainer answer ("just drop item 7") went through.
- **F23 (fixed, be2d95b, merged 14aebe7)**: the Zorin window (This PC shown)
  showed a Windows step session in its chat pane: a master's link coming up let the run store take that master's run.
- **F24 (fixed)**: the spec and quality review lines put "(by <model>)" into the step's Done note in the owner's
  PLAN.md; Mac b5's judge then paid a worker session to take them out. The Done note now carries the verdict without the
  reviewer; the run timeline still names it.
- **F25 (fixed)**: the runner never had a test browser on any machine, so every page check and page proof failed
  with "no test browser here" (Windows b7: the judge set two proofs aside for it). The run now takes the machine's
  headless browser, started only at the first page check.
- **F26 (fixed, f662871; not driven live yet)**: the start form covers the whole plan even when the run is limited to some steps: b8 (steps 1-2)
  was asked 26 grants, logins and secrets for steps 5 and 12 (live site, OAuth, Twilio, Telegram, WhatsApp). Proposal:
  items only for steps outside the run's range are shown folded as "for later steps", need no answer to sign, and are
  asked by the form of the first run that reaches them. Built as proposed; answered items are never asked again.
- **F27 (fixed, 7dea833 + f55e0e1, proven live)**: a step the import took as set aside (`[!]` in the file) could not be
  retried: no held record, so no "Try again", and the status dot only wrote the file, which a v2 plan treats as a view
  (b8: 0 done, 13 waiting). Now on a v2 plan the dot only shows the status, and a step the run's rows have set aside
  with no question open has "Try again" and "Skip this step", which change the rows and write the file again, with the
  owner's word in the timeline. Windows b8: Try again opened step 1 and the resumed run worked on it.
- **F28 (fixed, 2ce9a23)**: a step was set aside as "the agent's session failed" after it was ready. The agent's CLI
  moved a slow foreground `find` to the background by itself; after step_ready the turn kept waiting for it (z4), and
  the master's idle closing (10 minutes) killed the agent, which the turn read as a failure. Now a v2 turn whose
  step_ready was taken does not wait for background commands (as a ticked step in v1, bg1), and the idle closing
  leaves alone any session a run turn still follows.
- **F29 (fixed)**: the run panel opened for Resume had lost the steps range of the run it resumes (b8: "1-2" gone, a
  Resume as shown would have run all 13 steps). The panel is closed while a run goes, and the range lived only in it;
  the range and "only one step" are now kept with the plan's other run settings and come back when it opens again.
- **F30 (fixed)**: runner v2 ignored the steps range, "only one step" and the start line: b8 with "1-2" went on to
  steps 4 and 5 (stopped by hand). The run now works only on the chosen steps (a sub-step goes with its parent), a step
  that is not found runs nothing, and a run that did its chosen steps ends with the steps left for a later run named.
- **F31 (fixed, 228c220)**: the red proof links the project's `target/` into its temp copy, so the old code it builds there
  lands in the shared Rust build cache, and the project's next build can take it. b3 on the Mac and on Zorin (lanes
  baseline, f919c34): after step 1's red proof, step 2's `cargo test` failed with "cannot find function `count` in
  crate `wordfreq`" although `src/lib.rs` had it (Mac: a send-back, the agent ran `cargo clean` and found nothing to
  fix; Zorin: two failed packet test runs in the turn, then green). Round 1's "Mac b3: step 2 check failed once, then
  passed" was most likely the same. A fix could give the red proof its own build folder (`CARGO_TARGET_DIR` in the temp
  copy, or copy instead of link for Rust) or touch the restored files' times. Fixed: build folders (`target`, `.dart_tool`, `.gradle`) are no
  longer linked; the copy gets a copy-on-write clone where the disk offers one (APFS, btrfs, XFS), else builds
  from scratch, and a `CARGO_TARGET_DIR` set for all projects is pointed at the copy's own folder for its run.
  Dependency folders (`node_modules`, `vendor`, `.venv`, `venv`, `Pods`) stay linked.
- **F32 (fixed, ad4c0f7)**: the form chat did not see answers typed in the form but not signed yet; it told the owner twice the
  currency questions were "still yours to answer" while both were filled in (Mac b2). Now the unsigned answers go with each
  chat message (secret values never).
- **F33 (fixed, cb92162)**: the retro wrote DEVELOPMENT-TASKLIST.md into the owner's real folder while the run's work was still only
  in its copy (Mac b2, b6). Now it writes into the copy, and Apply the copy brings it over.
- **F34 (fixed, d824746 + 237bb33)**: the end report said "Waiting: 11 not proved" on b2 with every check green: the step agents' claims without a
  proof, some the same as checks that passed (`python3 -m py_compile invoice.py`).
- **F35 (plan fixed)**: b2's step 1 check "Total: 42.50" fails after step 2 adds the sign, so merge risk is high; the judge
  logged it as drift. The bank plan should say step 2 updates step 1's check.
- **F36 (fixed, 609ab50)**: in a fresh project the Plan view opened `content/plugins/imagecrush/PLAN.md`, a plugin's notes
  file with no numbered steps, instead of the real plan (Windows b8 on installed 0.1.91). Now a file without steps is
  picked only when no plan has steps.
- **F37 (fixed, 3d0d62b)**: the import made lettered steps (3a, 3b) sub-steps of 3; the runner never works a parent
  until its sub-steps are done, and 3a needs 3, so 3, 3a and 3b waited on each other with no line at all for step 3
  (Windows b8, installed 0.1.91: 4 done, 9 waiting). A parent would also have been marked done from its checks alone,
  its own work never given to an agent. Now a lettered step in a file is a step of its own, worked in plan order, and
  a parent that its sub-steps need is worked first (for plans imported before the fix).
- **F38 (fixed, 6b353e8 + c8d0bb8)**: a Done-when line in prose with a backticked word was imported as that word run
  as a command: `/login`, `false`, `/login/`, `tests/fixtures/telegram/` (b8 steps 3a, 3b, 7, 8, 9 could never pass).
  Now a span is a command only when it reads as one; otherwise the line is words. Plans imported before are repaired once.
- **F39 (fixed, 0605920)**: step 7's agent said its check could not run and gave the runnable test command; the runner
  set the step aside and asked the owner. Now the runner runs the offered check and, when it passes, swaps it and goes on.
- **F40 (fixed, c8ac7d9 + 56fc3a2)**: the run gate read the text inside heredocs (`cat > /tmp/ed.php <<'EOF'`) as
  commands; "reset token" in PHP code read as a login and the step's own edit was refused as "write service accounts".
  Heredoc text for files is no longer judged; a heredoc fed to a shell, ssh or sudo still is. The refusal line names the part.
- **F41 (fixed, ce6813f)**: the window asked for the start form several times at once and every ask imported the plan; each
  import added the title and intro again before its first step was refused (b10 Mac: the plan file had its preamble 4
  times). Imports now run one at a time, and a plan row an import left without steps keeps no prose.
- **F42 (fixed, ce6813f)**: a Done when (or Design, Goal, Allowed) line wrapped onto a second line kept only its first line;
  the rest stayed behind as a detail line above it. Now the continuation joins its line.
- **F43 (fixed, ce6813f)**: a run started at a later step is the range n to the end, kept as `(n, u64::MAX)`; the end was
  compared as a signed number (-1), so the run covered no step and ended at once saying the chosen steps were done.
- **F44 (fixed, 8143768)**: the start form said each run of `node notify.js` posts to the team chat, yet the agent's check
  run and the runner's verify each ran it: two posts. The plan agent now marks such a check as one that sends; a pass
  earlier in the same run is kept instead of sending again.
- **F45 (fixed, 8143768)**: the judge read one Done when line as a URL check plus a words check with the same words, and the
  plan file showed the line twice. A line is written once.

