# Jagnar user guide

## What Jagnar is

Jagnar is a light project handler and personal assistant from the Jagnar Team. One small window holds your projects,
plans, a code editor, terminals and a site preview, with agents that work for you while you do something else.
It also has a voice, screen jobs, its own web search, reminders and tasks, skills and a phone app.
The code editor works without an account. A free Jagnar account turns on the agent chat, plan runs and your other
machines. Settings, Agents has an AI features switch: off, Jagnar is a plain code editor and nothing is sent anywhere.

## Projects and folders

Add a project with the + next to Projects in the sidebar and pick its folder. Project settings holds its name, run
command, test command, preview address, where a plan step's changes come from, a test build and its secrets.
Removing a project from Jagnar is in the same place in the sidebar menu. A project can be opened in another window.
If a project's folder is gone, Jagnar says so; past chats can still be read.
From a terminal, `jagnar <folder>` or `jagnar .` opens a folder.

## The editor, files and terminals

The Explorer shows the project's files. Ctrl+P (Cmd on a Mac) goes to a file, Ctrl+Shift+F searches in the project
and can replace, Ctrl+S saves, Ctrl+F finds in the open file. Ctrl+J shows the terminal, Ctrl+Shift+J makes it big.
The editor can be split into groups. Git changes and history are in the side panel; reviews of changes also work
without git, from Jagnar's own snapshots. Run and debug is in the sidebar (F5).
Language servers (errors, completion, go to definition, rename, format) are installed from Settings, Languages, only
when you click Install.

## Chats and agents

Start a chat with New session in the sidebar. Type in the message box; the + menu attaches files from the computer or
the project, or a web page. Stop ends the command in hand and the agent's turn. You can add a message while it works.
When the agent asks for permission you can Approve, Decline, or allow it for the job or the session.
Shift+Tab switches the permission mode. Files the agent changed can be reviewed, reverted or rewound to an earlier
point. A long chat can be handed over to a fresh session with a note you can read and change first.
Each chat keeps its history; "Find a chat" searches them by title.
The agents are set in Settings, Agents (a coding agent installed on this computer, or Jagnar's own agent with
models on this computer or free models). Models and keys are in Settings, Models and providers. Settings, Team
sets who decides and who works.

## Plans: writing and reading them

The Plan view shows a task list file from the project: Markdown files named like DEVELOPMENT-TASKLIST.md, TODO.md,
PLAN.md or ROADMAP.md. Steps are checkbox lines such as `- [ ] 1. Add the export`.
Status marks: `[ ]` open, `[-]` started, `[x]` done, `[!]` blocked (it needs something first).
A step can say what it needs ("Needs: 3, 5") and which model does it ("Model: ...").
No plan yet? Ask the agent to write one, or use "Plan a request" and a strong model turns your request into steps.
On a step you can skip it, say you did your part, or let the run do it.

## Plans: running a plan

Open the Plan view, pick the plan file and press "Run the plan". Choose the agent, the model (as the plan says, or one
model for every step), where to start or which steps, the permission mode, a budget, how many agents work at the same
time and whether to stop after every step. A start form may ask once for the logins, secrets and permissions the run
needs. Each step runs in a fresh session and counts as done when it is marked done in the file.
What needs you is set aside while the other steps go on; questions come to the Inbox. The run screen shows what it is
doing now, what it waits for, your remembered decisions and the spend.
Settings, Models and providers has model routing with a monthly budget.

## The voice: Hey Jagnar

Set it up in Settings, Voice: turn on "Voice assistant", then "Wake word Hey Jagnar". With the wake word off it only
listens when you click the microphone in a chat. "Check my voice setup" takes about a minute and tunes it to your
microphone and speaker. "Teach it my voice" helps it hear your name for it. "Your own calling name" adds one more
name it answers to besides Jagnar. "Names and words to listen for" helps it spell people and sites.
Say "Hey Jagnar" and talk. It can open things, work the computer and talk to the chat.
Waiting for the wake word stays on this computer.

## Voice: keep listening and the listening sign

"Keep listening" in Settings, Voice is for a long conversation: no "Hey Jagnar" needed and quiet does not end it.
You can also say "Hey Jagnar, keep listening". It stays on until you say "stop listening" or click the assistant.
"While it listens, show" picks the sign that it hears you: a silent desktop notice, or a small bubble on top of
everything.

## Voice: reading aloud and other settings

Settings, Voice also has: Read chat replies aloud (or say "Hey Jagnar, read the replies" / "stop reading the
replies"), read a run's questions or Inbox questions aloud, say reminders aloud, what it calls you, deciding simple
things on this computer ("stop", "go on", "what time is it"), and which model it talks with. The bottom of that page
also keeps saved sign-ins it may type.

## The face (the assistant)

The face shows Jagnar listening, talking and working, with cards for the plan run, reminders and tasks. You can make
it bigger, float it on top of everything, open it in its own window on any monitor, move it to another screen or hide
it. The face icon in the title bar brings it back. Settings, Layout sets whether it sits over the plan and console,
and whether it floats while Jagnar is hidden.

## Screen jobs

Jagnar can work apps and websites on your screen: it looks, then clicks and types. Ask in a chat or by voice.
Acts such as sending or deleting are asked first unless a taught skill has earned them. Payments are always left to
you. On Windows, windows run as administrator need your Allow first. On a Mac, the needed permissions are in
Settings, Mac permissions. A task can also run a job in Jagnar's own off-screen browser.

## Web search and research

Jagnar has its own web search and page reader, so a chat or the voice can search and read pages without a paid
search service. Research answers a bigger question in the background: several searches, pages read, and a short
report with sources saved in the project's research folder. It takes a few minutes and uses your free model.

## Reminders

Ask in a chat or by voice ("remind me at 5 to call"), or add one in the Organiser (open it from the sidebar).
At the time you get a banner and an Inbox item with Done and Snooze. Reminders work with no window open.
They can also be said aloud (Settings, Voice) and sent by email or SMS (set up in Settings, Notifications).

## Tasks (timed jobs)

A task in the Organiser runs jobs in order at a time or every few minutes, hours or days: a command, a plan, agent
work or a job on the screen. It can have a time limit, a budget and a choice for missed times (run once when back, or
skip). Each task has Run now, Pause, History, Edit and Delete. Settings, Tasks and reminders has more.

## Skills

A skill is a job you taught Jagnar. In the Organiser, under Tasks, press "Watch me" and do a job you repeat, or say
"Hey Jagnar, watch me". You can also write one or type it. Then ask for the job ("Hey Jagnar, do the weekly order").
"Practise" tries it; what a skill may do without asking is earned only after a run you marked as gone right.
Skills belong to your account memory, so they follow you to your other machines. Saved sign-ins and cards are on the
same page.

## Memory

Memory (also in Settings, Memory) holds what agents should know about you and your projects. You can add, edit and
delete entries, and "Try it" shows what an agent would get for a request. About me and Tools and models can be synced
between your devices, sealed so jagnar.com cannot read them.

## Inbox and notifications

The Inbox holds questions a run waits on, approvals, reminders, run reports and sign-ins that need renewing, from
this PC or all machines. Settings, Notifications turns on desktop notifications, chooses what shows, sets quiet hours
and sets up email and SMS.

## Linked machines: your own devices

Sign in to the same Jagnar account on each computer (Settings, Account) and they find each other: no pairing is
needed for your own devices. "Your devices" lists them, and they can be renamed there or on jagnar.com under
Account, Devices. On a server, `jagnar-master login` signs in from its terminal. "Set up like another device" copies
another device's settings, models and providers once.

## Linked machines: pairing and servers

Pairing is for someone else's computer, such as a client's PC: on it, open Settings, Servers, turn on remote access
and press "Pair a device", then type the code it shows on your computer. A paired computer can be limited to chosen
projects. A Linux server or VPS can be added in Settings, Servers by its SSH address, running the jagnar-master
program; sign-in uses your SSH keys, never a typed password. Two-step sign-in can guard remote access.

## Switching machines

The machine switcher at the top of the sidebar picks which machine this window shows: its projects, files, git,
terminals and agents then work on that machine. A machine can also be opened in another window. Agent sessions on a
server keep going when your PC is off.

## Reaching machines from chats

A chat can reach your linked machines: machines_list names them and says which are online, machine_files lists,
reads and finds files there (read only), and machine_run runs a shell command there after you allow it (PowerShell on
Windows). In a terminal: `jagnar-master on <machine name> run '<command>'`. That machine needs one project open in
Jagnar. Phones cannot run commands.

## The phone app

The Android app follows your chats and machines: sign in with jagnar.com, or pair it with a computer (Machines, Pair
a computer, scan the code from "Pair a device"). It shows chats, plans and runs, changes, pictures and the Inbox,
where you can allow, deny or answer. It can be locked, and a computer may ask for your code.

## Settings sections

Open Settings with the gear button. Sections: Agents, Models and providers, Team, Servers, Memory, Tasks and
reminders, Backups, Account, Layout, Appearance, Languages, Start-up, Notifications, Voice, Updates and, on a Mac,
Mac permissions. The search box in Settings finds a setting. A chat can read settings and change one after you allow
it; keys and passwords are only set by you in Settings.
Appearance sets sizes and the minimap. Start-up runs commands with Jagnar and can start it in the background.
Backups makes a daily backup to a folder you choose and can restore it.

## Updates

Settings, Updates shows this version and the channel, with "Check now". With "Download updates by themselves" on, a
new version downloads and waits for "Restart to update"; with no window open it goes in by itself once no agent or
plan run is working. There is also Reload the window and Restart Jagnar.
