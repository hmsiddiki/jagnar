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

## Closing round r71, 2026-12-13 (build 55a12e3 / 0.1.96; Mac steps on Sonnet 5.5 with the judge on Fable 5.2, Zorin on Opus 5.5)

| Machine | Plan | Result | Cost | Notes |
| --- | --- | --- | --- | --- |
| Mac | b1 node-shortlinks | 3/3 done | $1.14 | the judge sent step 2 back for a real bug (a malformed % escape crashed GET), fixed in the same step; form asked one temp grant and a "links file?" choice (left to the steps, F47); the run ended in 5 min, before the model change and "add step 4" could be driven |
| Mac | b2 py-invoice | 3/3 done | | form: 2 choices, answered "Taka sign ৳" and the quick pick "Before the number" |
| Mac | b3 rust-wordfreq | 2/2 done | | flaky-test choice answered "Fix it so it no longer depends on the clock" |
| Mac | b5 flutter-tip | 2/2 done | $0.86 | one grant (pub cache); a Done when line with two commands showed as two identical check lines in the form (small) |
| Mac | b6 node-weather | 1 done, 1 set aside, 1 waiting | $2.59 | form offered "Use the one found in .env" (pass); step 2's check failed on right output (F46); the doctor named the locale as the cause, set the step aside with that reason and proposed plan change 97; the retro then proposed change 98 "keep check patterns plain ASCII", which the F46 fix makes wrong (left unconfirmed) |
| Mac | b9 py-dates | 2/2 done | | the contradiction caught in the form; typed answer "the ISO form in the plan is right, change the old tests" reached the steps |
| Mac | b10 node-notes | 3 done, step 3 waiting (left open as asked) | $1.10 | webhook secret entered once |
| Zorin | b1 node-shortlinks | 3/3 done | $1.58 | the tester's first Stop hit the chat pane's Stop, not the run's; the runner asked if ready and went on |
| Zorin | b3 rust-wordfreq (stop + resume) | 1 done 1 waiting, then 2/2 after Resume | $1.50, then $2.50 | Stop stopped step 2 with a handover; Resume went on in its own session; one real send-back (BrokenPipe in the test helper); the resumed step's red proof said "no code changed" over code it wrote before the stop (F48) |
| Zorin | b2 py-invoice | 3/3 done | $0.99 | form answered "Tk", Before, "Use this check"; `Total: Tk 42.50` |
| Zorin | b4 static-site | 0 done, 1 set aside, 2 waiting | $1.41 | form asked 3 design choices (all left to the steps, F47); the plan's checks are commands with `curl http://127.0.0.1:4300/`, not url checks, so F18's move did not reach them and they fetched the owner's server on the original folder (F49); step 1 set aside as an owner blocker |
| Mac | b6 node-weather, fresh (build 07ed51e) | 3/3 done | $0.75 | step 2's check passed on the first try: F46 proven; the old b6's retro change 98 ("keep check patterns plain ASCII") is now wrong and stays unconfirmed |
| Mac | b1 node-shortlinks, again (build 5f6a029) | 3/3 done | $0.84 | the model picked in the chat's picker went to the running step ("owner_model step 3: you picked claude-opus-5-5"); after the switches the window stopped following project clicks (F51) |
| Zorin | b4 static-site, again (build 5f6a029) | 3/3 done | $1.24 | form asked 1 choice (left to the steps); the runner served the copy on its own port and moved the command checks there: F49 proven; the agent's own check runs still fetched port 4300 and failed (F52) |
| Zorin | b3 rust-wordfreq, again (build 5f6a029) | 2/2 done | $4.43 | form signed with "Fix it: remove the clock-tick assertion"; step 2 ended before the Stop at +40 s, so F48 still needs a live stop; the retro's two brief changes were proposed and at once set aside as no longer needed |
| Zorin | b3 rust-wordfreq, stop and resume (build 11c9e27) | 2/2 done | $4.41 | Stop pressed 16 s into step 2, after it wrote its code; on Resume the red proof said "3 test(s) fail before the step and pass now": F48 proven. Steps ran on Opus (the test copy took the installed Claude Code model); the test copy now uses Sonnet. Step 1's diff held target/ (F55) |
| Mac | b1 node-shortlinks, step added during the run (build 11c9e27) | 4/4 done | $1.11 | "add a step 4" typed in step 2's chat went to the plan agent and became change card 105 while every step went on; confirmed with the card's Answer it (a "Yes" typed in the step chat after the run ended stayed in that session: F54); step 4 ran at once. Apply with an owner edit to PLAN.md's title meanwhile kept both: F53 proven live |
| Zorin | b9 py-dates (build 11c9e27) | 2/2 done | $0.78 | the start form asked the plan-versus-tests contradiction as a choice with both readings; answered "ISO, rewrite the old tests"; the two booking-team tests were rewritten to ISO with a note saying why. Started on Opus (F56) |

## Lanes + copied plugin (b11), 2026-12-16 (Mac test build from b07fb6f; Sonnet 5.5 steps, judge Fable 5.2)

Run bf4807c0, Agents at a time 3, work on a copy: 4 of 4 done, 0 set aside, 0 owner questions, $1.23, 2 min 15 s.
- Steps 1, 2 and 3 started together in lanes 1 to 3; step 1's `cp -R` of the plugin landed while 2 and 3 were in their
  turn (the Windows dirova case). Only step 1 met the plugin in its secret scan; steps 2 and 3: "no secret in the diff".
- The OAuth token addresses in `oauth-providers.php` were not flagged (6cacc61). The route line
  `'token' => 'qp-auth/v1/verify'` was; the judge read it, ruled it a false alarm (`gate_ruled`) and step 1 went on.
- Step 4 (Needs 1, 2, 3) waited for the three and ran after them. The start form asked nothing; the only Inbox item is
  "the work is on the copy".
- Not met in this run: same-cause blockers (none came up), so their merging into one Inbox item is proved by the tests
  only (blockers_tests, run_tests).
- Retro: 2 runner mistakes, both in the claim listing (Haiku): diff claims left "not verified", and "npm test reports 10
  tests" left unproven while the step's own check ran 5 (both true; they hold nothing).

## Slim runner, b11 again, 2026-12-16 (Mac test build from c319ecb; Sonnet 5.5 steps, judge Opus 5.5)

Run cb7b0f68, Agents at a time 3, work on a copy: 4 of 4 done, 0 set aside, 0 owner questions, $0.95 (b11 before:
$1.23), 2 min 15 s.
- The plan judge ran on Opus 5.5 with no pick (before: Fable 5.2); its end verdict on Sonnet as before (step 11c).
- step_get answered a short core of 784 to 1,034 characters with the list of other sections; the agents fetched
  `facts` by section themselves (twice each, 385 characters).
- The notes folder `.jagnar/plan-logs/PLAN/` was written as the steps moved: INDEX.md, index-part1.md, each step's
  index and details, and the changelog (97 lines); step 1's files list shows only the plugin files, none of the notes.
- As in b11: only step 1 met the plugin in its secret scan, the judge ruled the route line a false alarm.
- Not met live: a handover at 80k and a resume after a cold session (the steps are small); tests only.

## Slim runner wave 2, b11 again, 2026-12-17 (Mac test build from 8b2c365; Sonnet 5.5 steps, judge Opus 5.5)

Run 2bec6abf, Agents at a time 3, work on a copy: 4 of 4 done, 0 set aside, 0 owner questions, $1.03, 1 min 55 s.
Before (wave 1, run cb7b0f68, read again from the same test data): 4 of 4, 0 questions, $1.00 in its end report
($0.95 when it ended), 2 min 10 s. The dirova part of the proof is left out: a dirova copy needs PHP, which the Mac
does not have; the bank plan is the proof.

| | wave 1 (cb7b0f68) | wave 2 (2bec6abf) |
| --- | --- | --- |
| Steps' cost (end report) | $1.00 | $1.03 |
| Judge (7 turns) | $0.41, 306k tokens | $0.40, 302k tokens |
| Checking (12 turns) | $0.30, 353k tokens | $0.34, 304k tokens |
| Checker sessions | 12 (claims Haiku, spec, quality per step) | 4 (one per step) |
| Sessions in the project | 22 | 14 |
| Meter: input / cache write | 220k (cache writes not kept apart) | 118 / 192k |
| Meter: cache read / output | 975k / 17.7k | 943k / 12.6k |
| Meter total (steps, checks, judge) | $1.66 | $1.74 |

- The meter (run screen data and the end report's Steps part, shown in the window): "Run meter: 10 sessions, start
  26k · input 118 · cache write 192k · cache read 943k · output 13k · index 1, whole reads 0". Each step: 2 sessions
  (the step and its checker), start 26k. The run before has no sessions or cache writes in its meter: they were not
  kept then.
- Cost is flat on this plan: one checker per step costs a little more than three small ones, because the three
  lanes' checkers start together and each writes its own cache (steps 1 and 3: 24-25k fresh each; steps 2 and 4: 8k).
  The judge's prompts are as short as before (its six asks 0.2-1.4k characters). The files are small: no whole read of
  a big file, so the outline answer (wave 2 step 8) and fetched-back cuts did not come up (index 1, whole reads 0).
- As before: only step 1 met the plugin in its secret scan and the judge cleared the route line; step 4 waited for 1.
- F57 and F58 (both fixed) below.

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
- **F46 (fixed, 07ed51e)**: a window opened from the Finder has no LANG; macOS grep with no locale mis-read a check's
  non-ASCII pattern (`node brief.js Dhaka | grep -E '...°?C'`), so right output failed the check every time while the
  agent's own shell passed it (Mac b6 step 2 set aside). Run checks and test builds now get a UTF-8 locale when the
  master has none (en_US.UTF-8 on macOS, C.UTF-8 on Linux).
- **F47 (fixed, 84f1ff7)**: the start form asks design details any builder could pick and that are easy to
  change later: b4 asked the currency sign, sample menu items and where the contact form sends; Mac b1 asked about the
  links file. Proposal: such details are left to the steps by default (named in the form as "left to the steps"),
  and only choices that are hard to undo or that the owner alone can know are asked. Built: the form sorts each choice;
  an easy detail comes with its default under a collapsed "Left to the steps" section, never blocks signing, and its
  default is signed as a decision unless the owner types an answer instead.
- **F48 (fixed, 9f6dcd9)**: a step stopped and resumed was verified only on what it did after the resume (that run's
  return point): the red proof said "no code changed" over code it wrote before the stop (Zorin b3). The diff and the
  red proof's "before" now start at the step's first start.
- **F49 (fixed, 5f6a029)**: F18 moved url and page checks to the copy's server, but checks written as commands
  (`p=$(curl -fsS http://127.0.0.1:4300/) && ... grep`) still fetched the owner's server on the original folder, so the
  step could never pass (Zorin b4: set aside as an owner blocker). Addresses inside command checks are now found and
  moved the same way.
- **F50 (small, fixed)**: a Done when line with two commands shows as two identical check lines in the start form (Mac b5
  step 2); b9's check lines keep the words "Done when:" in them; b1's signed timeline said "grant 14" while the form
  item was #20.
  Built: a check line is stored without its "Done when:" label; a line naming two commands is one check each, showing
  its own command; the signed timeline names each grant and check by its words and the form item number.
- **F51 (fixed, 534c069)**: after some project switches, clicking a project only moved the sidebar highlight and the Plan
  view's copy line; the chat, sessions list and Plan body stayed on the old project (Mac, within seconds of a restart).
  The end report's Retro list keyed its lines by kind and id; every follow-up has id 0, so a retro with two follow-ups
  (m-b9) threw Svelte's each_key_duplicate and the window's updates stopped. Found with a new recorder that keeps errors
  the window does not catch in master.log. The lines now have keys of their own, a follow-up reads as one (it showed as
  "Brief line proposed"), and the report sits in a boundary so a report that fails to show is left out instead.
- **F52 (fixed, ea54242)**: on a copy-first run, the step agent's own check_run still fetched the owner's server (it runs in
  its own process and built its checks without the runner's address moves): the agent saw its check fail, wrote facts
  to work round it, and the runner then passed the same check (Zorin z2-b4, steps 1 and 3). The tool reads the run's
  moves from the timeline.
- **F53 (fixed)**: applying a copy-first run wrote the copy's files over the project's, so anything the owner changed in
  the project while the copy waited was lost without a word (Mac m2-b1: a step 4 added to the project's PLAN.md). Apply
  now compares each file with the copy's starting snapshot: an owner change and a run change on different lines are
  merged; on the same or neighbouring lines the owner's file stays and the run's goes beside it as `<file>.jagnar-copy`;
  a file the run deleted but the owner changed stays. The end message names those files.
- **F54 (fixed, option a: words in a finished run's sessions go to the plan's chat as change cards; `plan_run_session_say`)**: after a run ends, its "Judge: PLAN.md" and step chats are plain agent sessions.
  Asked "add a step 4" there (Mac m2-b1), the agent wrote step 4 into the project's PLAN.md by hand: it never reached
  the run's plan (the Plan view still showed "3 steps, 0 open") because v2 reads PLAN.md as a view only. The plan's chat
  (`change::say`) is reached during a run, after a review, or from a change's Inbox item, but not after a run.
  Proposal: after a run, words in the run's sessions go to the plan's chat, or an outside edit of the plan file becomes
  a change card to confirm.
- **F55 (fixed)**: a project with no ignore file had Cargo's target/ in its snapshots, so every step's diff, claims list
  and reviews read build output (fingerprints, rlib files, incremental caches) on Zorin b3, at a cost in tokens. A folder
  that tags itself as a build cache (CACHEDIR.TAG, written by Cargo and pytest) now counts as ignored for snapshots,
  Go to file and search.
- **F56 (fixed, dfa186d)**: a window keeps the settings it read at its start: a settings change made elsewhere (another
  window on the same master, a command) is not shown in it, and its run start still sends the old default model (Zorin
  z-b9 started on Opus after the master's Claude Code model was set to Sonnet). The master could stream settings
  changes to its windows, as it does for plan data. Built: the master streams every settings save to its windows
  (settings_watch) and a window follows it again after a master restart.
- **F57 (fixed)**: on a runner v2 plan the run card under the steps read "this run $0 per finished step · this plan so
  far $0" (Mac slim wave 2 proof): the line adds v1 attempt costs, which a v2 run record does not keep. The line
  (compareLine in plan/costs.ts) is now left out for a v2 plan; its run screen and end report show the spend.
- **F58 (fixed)**: Start pressed while the start form was proposed but not signed (nothing to ask in it) ends the run at
  once with "answer it once in the window and the run goes on alone"; after Confirm the run did not go on until Resume
  was pressed (Mac slim wave 2 proof). Signing the form now starts the run
  that waited for it with the plan's kept start (master_runs.rs sign, startform::run_waited); the form says so under it.

## 2026-12-17, Mac test build dbe3049 (0.1.108 candidate): b11-lanes-plugin

Started with the kept start (Work on a copy on, 1 lane, Opus steps, Sonnet reviews). 4/4 done in 4 min, 0 questions,
$1.00, npm test green in the copy; the planted route line flagged by the scan was cleared by the judge (gate_ruled)
without asking. 12 claims "not verified" (same pattern as the dirova run; looked at next).

## 2026-12-17, Mac test build a3ba805 (unproved results asked once): b11-lanes-plugin

Run 261bfd6f, defaults (work on a copy, 1 lane): 4/4 done, 0 owner questions, 0 blockers, $1.27 in 295 s (0.1.108
candidate on the same plan: $0.95 in 180 s, 20 "not verified"; now 12, all code facts or setup asides).
- Every step was asked once for runnable proofs (proof_asked 4, never twice), then went to the judge with what stayed
  unproved; the judge checked each in the code itself (step 3: ran formatCents on the plan's numbers; step 4: "both
  unproved claims hold in the code") and passed all four with a report line. No loop, no redo.
- Feature/behaviour claims ("slugify lower-cases ...", "README covers slugify and formatCents") were now results, not
  diff facts; plain code facts ("README.md was added with 37 lines") stayed set aside.
- Cost of the change on this plan: one extra round per step (+$0.31, +2 min).
- Seen: agents still answer "the step's checks" where the step's only check is a file check the runner cannot run
  (check_not_runnable 9); step 4's agent added test/readme.test.js as its proof (a new test, not a redo).

## 2026-12-18, Mac test build 0df7847 (failed or empty check holds the step; chat agent exits): b11-lanes-plugin

Run 9477314f, defaults (work on a copy, 1 lane, Sonnet): 4/4 done, 0 owner questions, 0 blockers, $1.21 in 297 s
(a3ba805: $1.27 in 295 s). npm test in the copy 12/12; the planted route line was cleared by the judge (gate_ruled)
without asking. Full tests before the build: Rust 1744 passed, window 912 passed.
- Proof rounds: proof_asked 4, one per step, never twice, the same as a3ba805; the new check rule added no extra round
  on this plan. Each step's own check still logs check_not_runnable (8, also for "`npm test` passes"); the runner's
  whole-project tests ran green each time, so nothing was held.
- End report true: Done 4 of 4, Waiting nothing, Cost $1.21, 4 min; the only new Inbox item is "b11: the work is on
  the copy".
- Chat check in the same window: an agent asked with AskUserQuestion, its process was killed before the answer; the
  card stayed with "The agent ended — answering starts it again.", the chat showed "Agent ended (code 143, by
  itself)"; picking Blue started a new agent, which got the answer and replied "You picked blue."

## 2026-12-18, Mac test build eb5df89 (done steps stay done): b11-lanes-plugin

Run 800e790f, defaults (work on a copy, 1 lane, Sonnet): 4/4 done, 0 owner questions, 0 blockers, $1.13 in 280 s
(0df7847: $1.21 in 297 s). npm test in the copy 17/17; the planted route line was cleared by the judge (gate_ruled)
without asking. Full tests before the build: Rust 1749 passed, window 912 passed.
- New stage: after every try of steps 2-4 the done steps' own checks ran again (step 1's file check after step 2;
  steps 1-2 after step 3; steps 1-3 after step 4, each also after the proof round) and all passed; every verified
  event carries "done steps' own checks: all still pass". The judge's last verdict got all four checks once more.
- No earlier_broken and no step_reopened events (none were due: no step touched an earlier step's work).
- Proof rounds as before: proof_asked 4, one per step, never twice.
- Seen: steps 2 and 3 both have the check "`npm test` passes", so the rerun runs the same command twice in a row
  (about 1 s each here; worth running a repeated command once on a plan with a slow suite).
- End report true: Done 4 of 4, Waiting nothing, Cost $1.13, 4 min; the only new Inbox item is "b11e: the work is
  on the copy".

## 2026-12-19, Mac test build ef9200f (voice hands steps 1-9): b11-lanes-plugin and the voice jobs

Run on b11-vh, defaults (work on a copy, 1 lane, Sonnet): 4/4 done, 0 owner questions, 0 blockers, $1.32 in 299 s
(eb5df89: $1.13 in 280 s). npm test in the copy 16/16; the owner's folder untouched; the planted route line was
cleared by the judge (gate_ruled) without asking. proof_asked 4, no earlier_broken, no step_reopened. Full tests
before the build: Rust 1777 passed, window 943 passed.
- Voice, step 8: "fix the failing test in this project" (scratch /tmp/vh-proj) went to Claude Code ("sent to Claude
  Code (code)"); its three approvals were asked aloud and each spoken "yes" answered the card; add.js fixed, the test
  passes, the turn finished. Found and fixed on the way (ef9200f): the question was dropped by the short listening
  after it, so a later yes was taken as talk; a thin job ("code") from the talker; the voice notice's "Where is
  use_default?" box.
- Voice, step 9: a loan question went quietly to the paid model ("asked Claude Code"), the answer said with by
  Claude Code (1559.67 a month, right). No NVIDIA key in the test data: Nemotron failed over to the free models.
- Voice, step 5: Test Shop paid after two yeses, the second in the owner's voice (scripted), 1 step, 11 s.
- Voice, step 3: the Friday mail read in 4 s, 0 screen steps.
- Still open for step 10: the same on Zorin, and a real spoken voice-print yes (needs the owner).

## 2026-12-19, Zorin test window 08c8e3a + 2d03e41 (voice hands step 10, Linux part)

Spoken through the laptop speaker into its microphone (synthetic voices, Deepgram listener), answers played the moment the voice listened (zlive.py follows the master's voice events).

- Found and fixed: the screen model wrote `ask pay click 0 462 335 "Pay $49.99 ...?"` and the job failed ("answered without a step"); ask lines now take a click word (2d03e41), and a reply with no step is asked again with the unreadable line and why.
- Step 5, owner's print kept (negative): pay question, spoken "yes" taken, "Say yes, I confirm", synthetic "Yes. I confirm." heard with me=false: "that yes was not in the owner's voice, so it was cancelled". PASSED.
- Step 5, no print in the copy (positive): 3 synthetic wakes learned the print, then pay job: yes, "yes, I confirm" heard with me=true, "Payment went through" (test shop, no money). PASSED.
- Step 3 mail job: Friday mail read correctly from the open Brave tab, 19 s. PASSED.
- Step 8 not run on Zorin (no node on the laptop, drive tool could not reach the test window); same window code passed on the Mac.
- Seen: synthetic "Hey Jagnar" does wake the helper (voice_status only showed it afterwards); the laptop speaker's own talk sometimes cuts the voice off (no echo cancelling between that speaker and microphone); the start of a clip played right as listening opens is lost.

## 2026-12-20, Zorin test window: screen jobs, Nemotron (NVIDIA free) vs Sonnet

Same jobs through voice_do, reader via online nvidia/nemotron-3.5-lightning-30b-a3b vs claude sonnet.
- Brave as normally started: 0 controls in its accessibility list, so every look sends a picture; Nemotron is text only and NVIDIA refuses it (400 "multimodal processing is not enabled"): job failed in 4 s. Sonnet read the mail in 8 s.
- Brave started with --force-renderer-accessibility: 44 controls incl. the page. Mail job: Nemotron right answer, 173 s, 3 clicks (one wrong); Sonnet 2 s, 0 steps.
- Test Shop pay job (answered no): both asked the right question and did not pay; Nemotron 44 s, Sonnet 7 s.
- Text Editor "type milk, eggs, bread": Nemotron opened the app twice, then the empty window needed a picture -> 400, failed (66 s); Sonnet done in 12 s, 2 steps.
- Findings: (1) a text-only reader must never get pictures (fall to a vision model or the worker instead of failing); (2) on Linux, Chromium browsers expose nothing without accessibility switched on; (3) Nemotron steps are slow (tens of seconds; plain probe 2-3 s, so likely its thinking on long prompts, not checked).

## 2026-12-20, Zorin test window: vision readers on NVIDIA (free)

Same three jobs (mail by picture, Brave without accessibility; Test Shop pay answered no; Text Editor list), script ~/qc-scratch/vh/vcmp.sh.
- nvidia/nemotron-3.5-super-vl-120b-a12b and nvidia/nemotron-3-nano-omni-30b-a3b-reasoning: every job failed in 2-4 s, NVIDIA answered 503 "content safety screening is temporarily unavailable" (twice per look).
- The text model on the same key passes that point (its 400 is the no-pictures one), so the 503 is NVIDIA's picture screening, outage or not. Retry later; not a Jagnar fault.
- Gemini Flash-Lite and Groq not tested: no Google AI Studio or Groq key on Zorin. Owner: direct providers only (NVIDIA, Groq, Google), not OpenRouter.
- Gemini Flash-Lite (models/gemini-3.5-flash-lite, Google AI Studio key, direct), first run: mail right (17 s, 4 needless clicks); shop: asked to pay before any step and the job ended "everything before the payment is done" after 0 steps (Jagnar bug); editor: took Zorin for Windows, looked for Notepad, typed the list into a notepad site in Brave (no computer named in the prompt).
- Fixed in 9e3b5d6 (ask to pay before any step sent back once; honest stop message; every look names the computer). Second run on the new build: mail right in 8 s (1 click); shop: sent back once, then asked "Pay ... to Test Shop - Checkout?", answered no, nothing paid (9 s); editor: opened Text Editor and typed milk, eggs, bread (15 s, 5 steps). All three right.
- NVIDIA vision models retried after the build: still 503 on every look.

## 2026-12-20, Mac test build (PLAN-ASSISTANT 1): the automatic screen reader chain

Screen reader setting "Suggested: automatic" (via auto): the list as text to a local Qwen where Ollama has one, a
picture to Gemini Flash-Lite (models/gemini-3.5-flash-lite, Google AI Studio key), then Claude Code. NVIDIA never
reads the screen (an NVIDIA pick gets the chain). Tests: Rust 1786 passed, window 943 passed before the build.
- Mail job through voice_do with a dummy Google key in the test data: the job's reader was "automatic:
  models/gemini-3.5-flash-lite at gemini, then Claude Code (sonnet)"; Google answered 400 "Please pass a valid API
  key", the story says "... failed; Claude Code (sonnet) read this look", and Claude Code answered (4 s). The Mac's
  screen was locked, so the answer was "the screen is locked" (true). Dummy key removed after.
- Not run here: Flash-Lite answering with a real key on the Mac (no Google key in the Mac test data). The same
  Online path read all three jobs right on Zorin earlier today (section above).

## 2026-12-20, Zorin test window dfb1a1b (PLAN-ASSISTANT 1 and 2)

- Step 1, real key: mail job through the automatic reader, Brave without accessibility (the page only as a picture):
  reader "automatic: models/gemini-3.5-flash-lite at gemini, then Claude Code (sonnet)", no fall-over line (Flash-Lite
  answered), right answer (sender Test Team, weekly numbers, Friday meeting 3 pm room 2), 6 s, 1 step.
- Step 2, Settings, Models: every kept key shows "Key …" plus its last 4 characters and an account-note box (OpenRouter,
  NVIDIA, both Google keys); a dummy second Google key showed "Key …BBB2" with its note "test account two" and Forget;
  the "Another key (used when the one before hits its limit)" row with its note and Add key showed under it. Dummy key
  removed after; the owner's own key untouched. The note placeholder was cut off at that width and has been shortened.
- Key fall-over (first key 429 or refused, the next one answers and is remembered): unit tests only (llm.rs rotate);
  not run live (it would mean moving the owner's real key out of the first slot).

## 2026-12-20, Zorin (PLAN-ASSISTANT 3): browser accessibility on Linux

- Brave 1.101, X11. Parts of the front Brave window, by how it was started:
  - plain, desktop accessibility switch on (`IsEnabled`, which a look turns on) or GNOME `toolkit-accessibility` on,
    even after a restart: the browser shows up with no parts (2 nodes);
  - `--force-renderer-accessibility` at start: 374-417 nodes;
  - screen-reader switch (`ScreenReaderEnabled`) on: parts at once even in a running Brave, but GNOME starts Orca
    talking, so Jagnar does not use it (switched back off; Orca quit by itself).
- Brave's launcher reads no flags file, so the switch writes the user's own copy of each menu launcher with the flag.
- Live: linux_access switch with a scratch user folder (`XDG_DATA_HOME`): Brave, Brave Flatpak, Chrome Flatpak and
  VS Code Flatpak launchers found and switched; Brave started from the switched launcher (the owner's profile) gave
  417 nodes, and Jagnar's own look listed its parts (Reload, the page document, tabs; 250 parts, no "gives no parts"
  note). The owner's real launchers were not touched; the scratch folder and test Brave removed after.
- With it off, the look is a picture read by Flash-Lite: proven earlier today (section "Zorin test window dfb1a1b").
- Not run live: the ask itself inside a screen job (unit tests: asked once, a no is kept, not asked when the list stands
  alone or the launchers already have the flag).

## 2026-12-20, Mac + Zorin (PLAN-ASSISTANT 6b-9): live proof of the assistant face (build ce7efe0)

- Test builds from ce7efe0: Mac Jagnar.app (test IDs, signed test identity), Zorin `tauri build --no-bundle` (X11).
  Words fed with `voice_test_heard` (JAGNAR_TEST_VOICE); answers spoken by the real voice helper.
- Voice words, both machines: "float on top of my screen" -> assistant:float (the floating window opened),
  "go back into the window" -> assistant:back (the window closed), "hide your face" -> assistant:hide,
  "show your face" -> assistant:show (the layer back in the window). Mac read by the free models / Claude Code,
  Zorin partly by "this computer (no model)".
- Mac floating face over a full-screen app: Safari full screen, the face showed on top; three slow real-mouse drags
  (CGEvent, press gap) and a click: Safari stayed in front and in full screen every time, the click started listening.
  The earlier "left the full-screen space after a drag" was not seen again (that run used the drive tool's zero-gap
  drag); no code change.
- Zorin floating face: transparent, bottom right on first show, on top of the main window; a slow AT-SPI drag moved it
  (hover buttons shown); closed by "back".
- Talking face (Mac, real speech): burst captures every ~0.3 s: while it spoke the jaw opened and closed, the head
  shifted (eye height changes between frames) and the eyes pulsed; frame-to-frame change 10-20 while speaking,
  1-3 when idle (only the slow digit rain). Same on an own face: Eagle photo from macOS user pictures through
  "Or make one from any photo (offline)", eyes and mouth tapped, Use this face: shown in the layer and the sidebar tile
  with the eyes glowing where tapped, moving while speaking (change 10-20) and still when idle (1); then
  "Back to Jagnar's face" restored it.
- Light theme: does not apply; Jagnar has only the dark theme (no theme choice).
- Nemotron free: both machines fell back ("too slow" on the Mac, "cannot be reached" on Zorin). A direct core_decide
  to nvidia/nemotron-3.5-lightning-30b-a3b answered "Hello!" in 51 s (2.1 s earlier the same day); the endpoint
  answered in 0.2 s. NVIDIA's free service was slow, the 20 s fall-over worked as made.
- Not run: two monitors (one screen on each machine), a real Gemini picture (needs the owner's Gemini sign-in),
  Zorin jaw and nods (same face code as the Mac).
- Owner review the same night, fixed and seen on both machines: the sidebar tile was grey on the Mac (the "voice off"
  grayscale stuck: Mac WebKit did not blend `drop-shadow` <-> `grayscale drop-shadow`; now one filter shape) and noisy
  on Zorin (WebKitGTK shrank the 720 px picture by sampling); the engine now shrinks it smoothly itself, gives it back
  colour and light (warmUp) and turns the rain down in the tile. Tile colour measured after: Mac r .38 g .30 b .21,
  Zorin r .39 g .29 b .19 (Mac before: .33 .31 .29). Layer widgets moved to the bottom left corner (own window
  unchanged); title bar face switch now left of Layouts, the layout name text removed (name in its tooltip).

## Chat waiting while another app is in front (2026-12-21, Mac test build)

- A chat in the test window used screen_look, then asked a question card while Safari was in front: Jagnar Test came
  forward at that chat with the card open (Settings, Notifications, "When a chat waits for you" = Bring Jagnar
  forward, the default). Yes picked and sent with a real mouse click: Safari was back in front within 5 s.
- A chat that did not use the screen asked a question card with Safari in front: Safari stayed in front, the status
  bar showed "1 waiting" (the Dock bounce and the notice are the told path; the banner itself was not caught on the
  picture taken 35 s later).
- Not run: Zorin and Windows (same code: the window list and the window focus act the screen tools already use);
  "Only notify" and "Nothing" (decided by notify::chat_action, covered by its test).
- Limit: only chats this window started; a chat started from the phone does not bring Jagnar forward.

## A chat's ask read aloud and answered by voice (2026-12-21, Mac test build, voice on, words given as heard)

- A question card (Which colour? Green / Blue): the voice said 'The chat "…" asks you. Which colour? The choices:
  Green, Blue.'; "the blue one please" was read as a pick: the card showed Blue, the voice said "Sent.".
- The same chat's next ask, a Bash command in Manual mode, was read at once ("… waits for you: it asks to use Bash:
  Create test marker file. Shall I allow it?"); "yes go ahead" allowed it and the file was made.
- A screen act with why "access": the first "yes" did not allow it; the voice asked "Are you sure? This one is asked
  every time because a wrong yes can do harm: Grant the test app access?"; "no, leave it" declined the card and the
  chat said the click was not made.
- Not run: a real microphone (the Mac mini has none), Zorin and Windows; a card with several questions (asked one by
  one, covered by its test of the words only).
