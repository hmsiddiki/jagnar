<script lang="ts">
  import { runVoiceAction } from "$lib/voiceActions";
  import { browserSearch } from "$lib/voiceFallback";
  import { contextMenu, copyText } from "$lib/stores/contextMenu.svelte";
  import { nativeSpellingMenu } from "$lib/spelling";
  import { platform } from "$lib/platform.svelte";
  import { credentialStoreLabel } from "$lib/platform";
  import AttachMenu from "./AttachMenu.svelte";
  import { clipboardFiles, pasteMayHoldPicture, pastedAttachments, pngFile } from "$lib/agent/paste";
  import ChatImage from "./ChatImage.svelte";
  import { NEAR_BOTTOM_PX, ReaderInput, followAfterScroll, followGrowth } from "$lib/agent/chatScroll";
  import { overruleIn } from "$lib/core/decider";
  import { reviewFreeTurn } from "$lib/stores/chatReview";
  import ArrowUp from "@lucide/svelte/icons/arrow-up";
  import Square from "@lucide/svelte/icons/square";
  import Mic from "@lucide/svelte/icons/mic";
  import { voice, type PcAct, type VoiceReply } from "$lib/stores/voice.svelte";
  import { handOffSay, jobToHand, sentLine, workerBrief } from "$lib/voiceHandOff";
  import {
    CHAT_VOICE_ASK,
    CHAT_VOICE_QUESTION,
    chatSendQuestion,
    chatWordsGo,
    draftSaid,
    followAfterSend,
    fromHeard,
    readOff,
    spokenAnswer,
    voiceOff,
    withDraft,
  } from "$lib/voiceFollow";
  import { PLACE_ASK } from "$lib/voiceAdd";
  import { listenAsks, nextAsk, type Ask } from "$lib/stores/chatFront";
  import { questionWords, spokenAsk, sureWords } from "$lib/stores/voiceAsks";
  import type { Question } from "$lib/agent/events";
  import Star from "@lucide/svelte/icons/star";
  import Bot from "@lucide/svelte/icons/bot";
  import CircleCheck from "@lucide/svelte/icons/circle-check";
  import CircleX from "@lucide/svelte/icons/circle-x";
  import LoaderCircle from "@lucide/svelte/icons/loader-circle";
  import ShieldQuestion from "@lucide/svelte/icons/shield-question";
  import AgentQuestionCard from "./AgentQuestionCard.svelte";
  import Brain from "@lucide/svelte/icons/brain";
  import Circle from "@lucide/svelte/icons/circle";
  import ListChecks from "@lucide/svelte/icons/list-checks";
  import StepCard from "./StepCard.svelte";
  import MentionPicker, { type Choice } from "./MentionPicker.svelte";
  import { agentFileInProject, inProject, insertMention, isImagePath, mentionAt } from "$lib/agent/mention";
  import { revertEdits, type Edit } from "$lib/agent/diff";
  import {
    matchesIn,
    laterChanges,
    rewindFrom,
    rewindText,
    rowsToOpen,
    searchItems,
    turnChanges,
  } from "$lib/agent/sessionTools";
  import { tokensK } from "$lib/agent/handover";
  import Pencil from "@lucide/svelte/icons/pencil";
  import Undo2 from "@lucide/svelte/icons/undo-2";
  import ChevronUp from "@lucide/svelte/icons/chevron-up";
  import ChevronDown from "@lucide/svelte/icons/chevron-down";
  import XIcon from "@lucide/svelte/icons/x";
  import Minus from "@lucide/svelte/icons/minus";
  import Plus from "@lucide/svelte/icons/plus";
  import { chatTextSize } from "$lib/chatTextSize.svelte";
  import Volume2 from "@lucide/svelte/icons/volume-2";
  import { readAloud } from "$lib/readAloud.svelte";
  import { listenerNow, systemDictate, withWords, type Dictation } from "$lib/dictation";
  import { lastAnswer } from "$lib/agent/speakable";
  import { getCurrentWebview } from "@tauri-apps/api/webview";
  import { api, errorText } from "$lib/api";
  import { tick, untrack } from "svelte";
  import { agent } from "$lib/stores/agent.svelte";
  import { shownError } from "$lib/stores/linkState.svelte";
  import { projects } from "$lib/stores/projects.svelte";
  import { editor } from "$lib/stores/editor.svelte";
  import Settings2 from "@lucide/svelte/icons/settings-2";
  import {
    clockTime,
    currentModel,
    formatCost,
    formatTokens,
    looksLikeCall,
    settleTools,
    timelineRows,
    type Item,
    type Row,
  } from "$lib/agent/events";
  import ChevronRight from "@lucide/svelte/icons/chevron-right";
  import Search from "@lucide/svelte/icons/search";
  import FileDown from "@lucide/svelte/icons/file-down";
  import { save as saveDialog } from "@tauri-apps/plugin-dialog";
  import { exportFileName, exportMarkdown } from "$lib/agent/exportChat";
  import { renderMarkdown } from "$lib/agent/markdown";
  import { openUrl } from "@tauri-apps/plugin-opener";

  /** Links in an answer open in the user's browser, not inside Jagnar. */
  function openLink(e: MouseEvent) {
    const a = (e.target as HTMLElement).closest("a");
    if (!a) return;
    e.preventDefault();
    const href = a.getAttribute("href") ?? "";
    if (/^https?:\/\//.test(href)) openUrl(href);
  }
  import { modelLabel, paidAgent } from "$lib/agents/providers";
  import { layout } from "$lib/layout/layout.svelte";
  import { relPath } from "$lib/dap/protocol";
  import { ui } from "$lib/stores/ui.svelte";
  import { settings } from "$lib/stores/settings.svelte";
  import { gate } from "$lib/stores/gate.svelte";
  import { account } from "$lib/stores/account.svelte";
  import { wizard } from "$lib/stores/wizard.svelte";

  /** No paid agent and no free models yet: Jagnar's own agent can be set up for free. */
  async function signInHere() {
    await account.signIn(null);
    await gate.refresh();
  }

  function setUpFreeAi() {
    settings.set("agent", "jagnar");
    agent.newSession();
    wizard.open = true;
    // O2-A: from the chat's card the setup runs by itself after one yes.
    wizard.auto = true;
    // ST1 flow 31 n31a: the wizard is on Models and providers. Agents opened with "Install Claude Code" on top and no
    // wizard in sight, so a new user who pressed "Set up free AI" saw the paid agent's install instead.
    ui.openSettings("models");
  }
  import ModePicker from "./ModePicker.svelte";
  import { ask } from "$lib/stores/confirm.svelte";
  import {
    askedToResume,
    guidanceNote,
    isGoOnOrder,
    isStopOrder,
    isYes,
    looksSecret,
    stoppedChatNote,
    afterRunNotice,
  } from "$lib/plan/guidance";
  import { isLimit } from "$lib/plan/limits";
  import { runner } from "$lib/stores/runner.svelte";
  import { working as agentsWorking, workingText } from "$lib/stores/working.svelte";
  import CommandMenu from "./CommandMenu.svelte";

  let commandsOpen = $state(false);

  // @ mentions: the "@query" the caret is in, and the picker's choices.
  let mention = $state<{ start: number; query: string } | null>(null);
  let mentionChoices = $state<Choice[]>([]);
  let mentionSelected = $state(0);
  function findMention() {
    const box = agent.input;
    mention = box && box.selectionStart === box.selectionEnd ? mentionAt(agent.draft, box.selectionStart) : null;
  }
  async function pickMention(c: Choice) {
    const box = agent.input;
    if (!mention || !box) return;
    const done = insertMention(agent.draft, mention.start, box.selectionStart, c.mention);
    agent.draft = done.text;
    mention = null;
    await tick();
    box.focus();
    box.setSelectionRange(done.caret, done.caret);
  }

  // Files dropped onto the message box (from the file manager): images are attached, files of the project are
  // mentioned (the agent reads them itself, only as much as it needs), other files are attached.
  let composer = $state<HTMLFormElement>();
  let dropping = $state(false);
  function overComposer(x: number, y: number): boolean {
    const r = composer?.getBoundingClientRect();
    const dpr = window.devicePixelRatio || 1;
    return !!r && x / dpr >= r.left && x / dpr <= r.right && y / dpr >= r.top && y / dpr <= r.bottom;
  }
  async function dropped(paths: string[]) {
    const p = projects.current;
    if (!p) return;
    const mentions: string[] = [];
    const errors: string[] = [];
    for (const path of paths) {
      const rel = inProject(p.path, path);
      if (rel && !isImagePath(path)) {
        mentions.push(`@${rel}`);
        continue;
      }
      try {
        agent.attachments = [...agent.attachments, await api.attachments.file(path)];
      } catch (e) {
        errors.push(errorText(e));
      }
    }
    if (mentions.length) {
      const sep = agent.draft && !/\s$/.test(agent.draft) ? " " : "";
      agent.draft = `${agent.draft}${sep}${mentions.join(" ")} `;
    }
    agent.error = errors.join(" ");
    agent.input?.focus();
  }
  // Step 56: reading aloud stops when another chat is shown or the pane closes.
  $effect(() => {
    void agent.selectedId;
    return () => readAloud.stop();
  });
  // The pane closing while a chat the voice ran works: the face no longer counts it.
  $effect(() => () => {
    if (voiceChat) {
      voiceChat = false;
      voice.chatEnded();
    }
    // PLAN-VOICE-HANDS J: a chat the voice followed in this pane is no longer followed.
    if (voice.chatFollow?.window.startsWith(`${myWindow}|`)) voice.chatFollow = null;
  });

  $effect(() => {
    let stop: (() => void) | null = null;
    let gone = false;
    getCurrentWebview()
      .onDragDropEvent((e) => {
        const d = e.payload;
        if (d.type === "leave") dropping = false;
        else if (d.type === "enter" || d.type === "over")
          dropping = !!projects.current && overComposer(d.position.x, d.position.y);
        else if (d.type === "drop") {
          const over = overComposer(d.position.x, d.position.y);
          dropping = false;
          if (over && d.paths.length) void dropped(d.paths);
        }
      })
      .then((u) => (gone ? u() : (stop = u)))
      .catch(() => {});
    return () => {
      gone = true;
      stop?.();
    };
  });

  /** Right-click in the message box: cut, copy, and paste that also takes images (like Ctrl+V). */
  function boxMenu(e: MouseEvent) {
    const box = agent.input;
    const picked = box ? agent.draft.slice(box.selectionStart, box.selectionEnd) : "";
    const groups = [
      [
        {
          label: "Cut",
          hint: "Ctrl+X",
          disabled: !picked,
          action: () => {
            copyText(picked);
            if (box) agent.draft = agent.draft.slice(0, box.selectionStart) + agent.draft.slice(box.selectionEnd);
          },
        },
        { label: "Copy", hint: "Ctrl+C", disabled: !picked, action: () => copyText(picked) },
        { label: "Paste", hint: "Ctrl+V", action: () => pasteFromMenu() },
      ],
    ];
    // Spelling: this menu goes under the spell checker's fixes (Windows: once WebView2 hands them over; Mac and Linux:
    // the window's menu asks the system's spell checker).
    if (nativeSpellingMenu(box)) {
      contextMenu.setFieldGroups(groups);
      return;
    }
    contextMenu.show(e, groups);
  }
  async function pasteFromMenu() {
    const box = agent.input;
    try {
      const items = await navigator.clipboard.read();
      const files: File[] = [];
      let text = "";
      for (const item of items) {
        const type = item.types.find((t) => /^image\/(png|jpeg|gif|webp)$/.test(t));
        if (type) files.push(new File([await item.getType(type)], "image.png", { type }));
        else if (item.types.includes("text/plain")) text += await (await item.getType("text/plain")).text();
      }
      if (files.length) {
        const images = agent.attachments.filter((a) => a.kind === "image").length;
        const got = await pastedAttachments(files, images);
        agent.attachments = [...agent.attachments, ...got.attachments];
        agent.error = got.errors.join(" ");
      } else if (text && box) {
        const at = box.selectionStart;
        agent.draft = agent.draft.slice(0, at) + text + agent.draft.slice(box.selectionEnd);
        await tick();
        box.setSelectionRange(at + text.length, at + text.length);
      }
      box?.focus();
    } catch {
      agent.error = "The clipboard could not be read here; press Ctrl+V in the message box instead.";
    }
  }

  // Paid decides, free works (24b): when the free models fail a request (with Auto, not a model the user picked), the
  // paid agent takes it over by itself. Once per session.
  const handedOver = new Set<string>();
  $effect(() => {
    const last = agent.items[agent.items.length - 1];
    const id = agent.selectedId;
    if (!last || last.kind !== "result" || last.ok || !id || handedOver.has(id)) return;
    const team = settings.value.team;
    if (
      agent.provider.id === "jagnar" &&
      agent.model === "auto" &&
      agent.info?.available &&
      (team.mode === "paid-decides" || team.mode === "priority") &&
      projects.current
    ) {
      handedOver.add(id);
      // Untracked: what the hand-over changes must never re-run this.
      const pid = projects.current.id;
      untrack(() => agent.handToPaid(pid));
    }
  });

  // Paid agent on top (24e): a free chat turn that ended well and changed files is reviewed by the paid agent.
  $effect(() => {
    const last = agent.items[agent.items.length - 1];
    if (!last || last.kind !== "result" || !agent.freeTurn || !projects.current) return;
    const p = projects.current;
    untrack(() => {
      if (last.ok) reviewFreeTurn(p);
      else agent.freeTurn = null;
    });
  });

  // Free decides, paid works, with the paid agent on top (24e): its answer can overrule the free pick.
  $effect(() => {
    const last = agent.items[agent.items.length - 1];
    if (!last || last.kind !== "result" || !agent.freePicked || !projects.current) return;
    const answer = [...agent.items].reverse().find((i) => i.kind === "text");
    const why = answer && answer.kind === "text" ? overruleIn(answer.text) : null;
    const pid = projects.current.id;
    untrack(() => {
      if (why) agent.overrule(pid, why);
      else agent.freePicked = null;
    });
  });

  function openAgentSettings() {
    if (!layout.state.workVisible) layout.toggleWork();
    ui.show("agents");
  }

  let scroller: HTMLDivElement;

  /** Groups and folds the user opened (by row id; a new session starts folded). */
  let opened = $state(new Set<string>());
  $effect(() => {
    void agent.selectedId;
    opened = new Set();
  });
  function toggle(id: string) {
    const next = new Set(opened);
    if (!next.delete(id)) next.add(id);
    opened = next;
  }

  let project = $derived(projects.current);
  let session = $derived(agent.selected);
  let running = $derived(agent.busy || session?.status === "running" || session?.status === "waiting");

  // O4 (owner, 2026-12-01): the microphone button only types: what is said goes into the box, the user sends it.
  // "Hey Jagnar" is a voice assistant: it answers out loud and writes nothing in the chat unless the user asks it to
  // (a message, or work for the agent); "read the replies" / "stop reading them" switch reading the chat's replies
  // aloud (the model reads the meaning, any language). With that on, every finished reply in the main window's chat is
  // read aloud, typed or said.
  const myWindow = getCurrentWebview().label;
  /** PLAN-VOICE-HANDS J: the chat the voice may follow: this pane's window and the session shown in it. */
  const followKey = () => `${myWindow}|${agent.selectedId ?? ""}`;
  // What the followed chat's box holds, for the voice's models (read back and changed by voice).
  $effect(() => {
    const d = agent.draft;
    if (voice.chatFollow?.window === followKey()) voice.box = d;
  });
  /** What the voice's current listening is for, and the window it belongs to. */
  let listenFor: { kind: "dictate" | "talk"; window: string } | null = null;
  let dictating = $state(false);
  /** The last message went in by "Hey Jagnar": after its reply is read, it listens for a follow-up. */
  let talkTurn = false;
  /** The turn running is a chat or job the voice ran, counted for the face being busy. */
  let voiceChat = false;
  /** PLAN-VOICE-HANDS 8: the turn running is a job the voice handed over: its result is said aloud when it ends. */
  let workTurn = $state(false);
  /** The worker's approvals the voice asked about already. */
  const askedApprovals = new Set<string>();

  // PLAN-VOICE-HANDS 8: the worker of a handed-over job waits for an approval: the voice asks it aloud, and the spoken
  // yes or no answers the card (the card stays in the chat too).
  $effect(() => {
    if (!workTurn || myWindow !== "main") return;
    const waiting = agent.items.find(
      (i): i is Extract<Item, { kind: "approval" }> =>
        i.kind === "approval" && i.state === "pending" && !i.questions?.length,
    );
    if (!waiting || askedApprovals.has(waiting.id)) return;
    askedApprovals.add(waiting.id);
    const question = `${agent.provider.name} asks to use ${waiting.tool}: ${waiting.summary}. Shall I allow it?`;
    untrack(() => {
      voice.pending = { act: "approval", target: waiting.id, question };
      void voice.speak(question, true).catch(() => {});
    });
  });

  // The approval the voice asked about was answered on the card (or the chat moved on): the question is gone.
  $effect(() => {
    const p = voice.pending;
    if (p?.act !== "approval" || p.session) return;
    const still = agent.items.some((i) => i.kind === "approval" && i.id === p.target && i.state === "pending");
    if (!still) untrack(() => (voice.pending = null));
  });

  // Owner 2026-12-21: while the voice is on, any chat of This PC that waits for a permission or a question card is
  // read aloud with its name, and the spoken answer goes back to that chat (voiceAsks.ts). One at a time; the card
  // stays in its chat and whichever answer comes first counts.
  /** Asks waiting their turn to be read, and the one read now (its card's questions and the answers so far). */
  let askQueue: Ask[] = [];
  let reading: { ask: Ask; questions: Question[]; index: number; answers: Record<string, string> } | null = null;

  function readNext() {
    if (reading || voice.pending || !voice.on) return;
    const ask = askQueue.shift();
    if (!ask) return;
    const s = spokenAsk(ask);
    reading = { ask, questions: s.questions, index: 0, answers: {} };
    voice.pending = s.questions.length
      ? {
          act: "question",
          target: ask.rid,
          session: ask.session,
          question: s.text,
          options: s.questions[0].options.map((o) => o.label),
        }
      : { act: "approval", target: ask.rid, session: ask.session, question: s.text, risky: s.risky };
    void voice.speak(s.text, true).catch(() => {});
  }

  /** The ask read now is done (answered here or elsewhere): the next one, if any, after a moment. */
  function askDone(session: string) {
    reading = null;
    voice.pending = null;
    // A chat may hold another request (several tools at once): read it too.
    setTimeout(() => {
      const more = nextAsk(session);
      if (more && !askQueue.some((a) => a.rid === more.rid)) askQueue.unshift(more);
      readNext();
    }, 1500);
  }

  $effect(() => {
    if (myWindow !== "main") return;
    return listenAsks((e) => {
      if (e.kind === "ask") {
        // A handed-over voice job's own approvals are asked by its effect above.
        if (workTurn && e.ask.session === agent.selectedId) return;
        if (!voice.on || askQueue.some((a) => a.rid === e.ask.rid) || reading?.ask.rid === e.ask.rid) return;
        askQueue.push(e.ask);
        readNext();
      } else {
        askQueue = askQueue.filter((a) => a.rid !== e.rid);
        if (reading?.ask.rid === e.rid) askDone(e.session);
      }
    });
  });

  /** A spoken answer to the chat ask read now. True when it was one (nothing else is done with it). */
  async function answerAsk(r: VoiceReply): Promise<boolean> {
    const p = voice.pending;
    const now = reading;
    if (!now || !p?.session || p.session !== now.ask.session) return false;
    const { ask } = now;
    try {
      if (p.act === "approval" && r.do === "confirm") {
        if (r.yes && p.risky) {
          // Asked every time: a second clear yes.
          voice.pending = { ...p, risky: false, question: sureWords(ask) };
          void voice.speak(sureWords(ask), true).catch(() => {});
          return true;
        }
        await agent.respondIn(ask.session, ask.rid, r.yes);
        askDone(ask.session);
        void voice.speak(r.yes ? "Allowed." : "Declined.", false).catch(() => {});
        return true;
      }
      if (p.act === "question" && (r.do === "pick" || r.do === "confirm")) {
        const q = now.questions[now.index];
        // A yes or no to a card without matching choices is said as words.
        now.answers[q.question] = r.do === "pick" ? r.answer : r.yes ? "Yes" : "No";
        now.index++;
        const next = now.questions[now.index];
        if (next) {
          const words = questionWords(next);
          voice.pending = { ...p, question: words, options: next.options.map((o) => o.label) };
          void voice.speak(words, true).catch(() => {});
          return true;
        }
        await agent.answerIn(ask.session, ask.rid, now.answers);
        askDone(ask.session);
        void voice.speak("Sent.", false).catch(() => {});
        return true;
      }
    } catch {
      askDone(ask.session);
      void voice.speak("That was answered already, or the chat has ended.", false).catch(() => {});
      return true;
    }
    return false;
  }

  /** PLAN-VOICE-HANDS 8: a real job goes to the worker in a new session; its result is said aloud when it ends. */
  async function onWork(r: Extract<VoiceReply, { do: "work" }>, projectId: string) {
    const seat = voice.seat();
    if (!("kind" in seat)) {
      void voice.speak(`I cannot hand this over: ${seat.none}`, false).catch(() => {});
      return;
    }
    // A job run by voice: keep listening holds while it works (owner 2026-12-22).
    await voice.keepJobStart();
    void voice.speak(r.say || handOffSay(r.why, seat), false).catch(() => {});
    voice.logTurn(r.job, "work", sentLine(seat, r.why));
    const brief = workerBrief({ job: r.job, why: r.why, talk: voice.history, windows: voice.lastWindows });
    workTurn = true;
    if (!(await agent.startWith(projectId, seat.agentId, brief))) {
      workTurn = false;
      voice.keepJobEnd();
      void voice.speak(`${seat.name} could not start the job.`, false).catch(() => {});
    }
  }
  /** PLAN-VOICE-HANDS 26: a plan for a found project (or the open one) goes to the worker as other work does. */
  async function onPlan(r: Extract<VoiceReply, { do: "plan" }>) {
    const h = voice.planHandOff(r, project && !project.missing ? { id: project.id, name: project.name } : null);
    if ("say" in h) return void voice.speak(h.say, true).catch(() => {});
    await voice.keepJobStart();
    void voice.speak(r.say || handOffSay("plan", h.seat), false).catch(() => {});
    workTurn = true;
    if (!(await agent.startWith(h.projectId, h.seat.agentId, h.brief))) {
      workTurn = false;
      voice.keepJobEnd();
      void voice.speak(`${h.seat.name} could not start the job.`, false).catch(() => {});
    }
  }
  // The voice's own keep listening ends after ten quiet minutes (the main window looks, once each half minute).
  $effect(() => {
    if (myWindow !== "main") return;
    const timer = setInterval(() => void voice.keepTick().catch(() => {}), 30_000);
    return () => clearInterval(timer);
  });
  let turnStart = 0;
  let wasRunning = false;
  let lastRead = "";
  $effect(() => {
    void voice.follow();
    return voice.onEvent((e) => {
      if (e.ev === "listening") {
        const why = String(e.why ?? "");
        // Teaching the wake word (Settings, Voice): what is heard is the user saying the name, not a question.
        // A talk starts (the name, the microphone button or a follow-up): the thinking session gets ready (S2).
        if ((why === "wake" || why === "button" || why === "followup" || why === "stay") && myWindow === "main")
          voice.warm();
        if (why === "teach") listenFor = { kind: "dictate", window: "teach" };
        else if (why.startsWith("dictate:")) listenFor = { kind: "dictate", window: why.slice(8) };
        else if (why === "wake" || !listenFor) listenFor = { kind: "talk", window: "main" };
        dictating = listenFor.kind === "dictate" && listenFor.window === myWindow;
      } else if (e.ev === "wake") {
        listenFor = { kind: "talk", window: "main" };
        if (myWindow === "main") voice.warm();
        // Called three times in five minutes: keep listening goes on by itself (owner 2026-12-22).
        if (myWindow === "main") void voice.keepWake();
        dictating = false;
      } else if (e.ev === "heard") {
        // Heard with the window closed: Jagnar opened, and the main window takes it.
        const to = listenFor ?? { kind: "talk", window: "main" };
        const text = String(e.text ?? "").trim();
        if (to.window !== myWindow || !text) return;
        if (to.kind === "dictate") {
          agent.draft = agent.draft.trim() ? `${agent.draft.trimEnd()} ${text}` : text;
          void tick().then(() => agent.input?.focus());
          dictating = false;
          listenFor = null;
          void voice.stop().catch(() => {});
        } else if (voice.wantsCode()) {
          // Voice hands step 6: a one-time code goes to the job itself, never to the meaning model.
          void voice.giveCode(text).then((r) => {
            if (r === "words") void spoken(text);
          });
        } else {
          // A turn that says nothing still ends (the helper waits for an answer otherwise).
          const t = voice.turn;
          void spoken(text).finally(() => voice.settleTurn(t));
        }
      } else if (e.ev === "nothing" || e.ev === "off" || e.ev === "idle") {
        dictating = false;
        if (e.ev !== "idle") listenFor = null;
      }
    });
  });

  /**
   * The open chat for the voice (owner, 2026-12-01: "tell me about the last chat" was answered with "I have no record"):
   * its last ten messages, each cut short, so questions about it can be answered out loud.
   */
  /** The agent's finished replies in the open chat, oldest first (whole, for reading aloud). */
  function agentReplies(): string[] {
    return agent.items
      .filter((i): i is Extract<Item, { kind: "text" }> => i.kind === "text" && !i.live)
      .map((i) => i.text);
  }

  function chatForVoice(): string {
    const lines = agent.items
      .filter(
        (i): i is Extract<Item, { kind: "user" | "text" }> =>
          (i.kind === "user" || i.kind === "text") && !("live" in i && i.live),
      )
      .slice(-10)
      .map((i) => {
        const t = i.text.replace(/\s+/g, " ").trim();
        return `${i.kind === "user" ? "User" : "Agent"}: ${t.length > 500 ? `${t.slice(0, 500)}…` : t}`;
      });
    return lines.join("\n");
  }

  /** Words said after "Hey Jagnar": answered out loud; the chat gets them only when the user asks for it. */
  /** A2 "what is running": the plan run on screen and the agents working, here and on the other machines. */
  function runningForVoice(): string {
    const parts: string[] = [];
    if (runner.running) parts.push(`a plan run${runner.run ? ` (${runner.run.file})` : ""} on the machine shown`);
    const here = agentsWorking.counts[""] ?? 0;
    if (here) parts.push(`${workingText(here)} on This PC`);
    const elsewhere = Object.entries(agentsWorking.counts).reduce((a, [m, c]) => (m ? a + c : a), 0);
    if (elsewhere) parts.push(`${workingText(elsewhere)} on other machines`);
    return parts.join("; ") || "nothing (no plan run, no agent working)";
  }

  /** A2: something on This PC; a change (closing an app) is asked first and done on the user's yes. */
  async function onPc(r: Extract<VoiceReply, { do: "pc" }>) {
    if (r.act === "close_app") {
      const question = r.say || `Shall I close ${r.target}?`;
      voice.pending = { act: r.act, target: r.target, question };
      void voice.speak(question, true).catch(() => {});
      return;
    }
    try {
      const res = await voice.pc(r.act, r.target);
      if (r.act === "find") {
        const found = res.found ?? [];
        voice.found = found;
        const names = found.slice(0, 3).map((f) => f.split(/[\\/]/).pop());
        void voice
          .speak(
            found.length
              ? `I found ${found.length === 1 ? "one file" : `${found.length} files`}: ${names.join(", ")}. Shall I open one?`
              : `I found no file called ${r.target}.`,
            found.length > 0,
          )
          .catch(() => {});
        return;
      }
      void voice.speak(r.say || "Done.", false).catch(() => {});
    } catch (e) {
      void voice.speak(e instanceof Error ? e.message : String(e), false).catch(() => {});
    }
  }

  /** PLAN-SEARCH 6: a research in the background; the talk goes on meanwhile, and its report opens when it is there. */
  async function research(question: string) {
    const at = project && !project.missing ? { id: project.id, path: project.path } : null;
    if (!at) return void voice.speak("Open a project first: I save the report there.", true).catch(() => {});
    if (voice.status?.settings.search === "off")
      return void voice.speak("My web search is turned off in Settings, Voice.", false).catch(() => {});
    try {
      const work = voice.research(question, at.path);
      if (voice.researching?.question === question && !voice.researching.id)
        void voice.speak("I am looking into it. I will tell you when the report is there.", false).catch(() => {});
      const r = await work;
      if (r.state === "stopped") return void voice.speak("The research is stopped.", false).catch(() => {});
      if (r.state === "failed" || !r.path) throw new Error(r.error || "The research did not work.");
      // Opened only while its project is still the one shown: the user may have gone on elsewhere.
      const rel = project?.id === at.id ? relPath(at.path, r.path) : null;
      if (rel) {
        if (!layout.state.workVisible) layout.toggleWork();
        await editor.open(at.id, rel);
      }
      void voice
        .speak(`The report is ready, in the project's research folder. ${r.short ?? ""}`.trim(), true)
        .catch(() => {});
    } catch (e) {
      void voice.speak(e instanceof Error ? e.message : String(e), true).catch(() => {});
    }
  }

  async function spoken(text: string, facts = "") {
    const turn = voice.turn;
    // K4: during a lesson every word is a note for its steps (the model only decides whether it ends).
    if (voice.lesson && !facts) void voice.noteLesson(text).catch(() => {});
    // The project the user works in counts as found: "this project" puts a reminder or task with it.
    voice.openProject = project && !project.missing ? { id: project.id, name: project.name } : null;
    const r = await voice.respond(
      text,
      project && !project.missing ? project.name : "",
      chatForVoice(),
      runningForVoice(),
      facts,
    );
    // The user went on talking while this was thought about: the whole talk is answered when it ends, not this part.
    if (voice.turn !== turn) return;
    // Talk meant for the voice: the ten quiet minutes of its own keep listening count from here.
    if (r.do !== "ignore") voice.keepTalk();
    if (r.do === "search") {
      // S6: fresh facts from a web search, then the same question again with them (one search only).
      if (facts) return void voice.speak("I could not find that in the search results.", true).catch(() => {});
      // The voice's search is off or did not work (no network): asked first, then opened in the user's own browser on
      // their yes.
      const off = voice.status?.settings.search === "off";
      const askBrowser = () => {
        const inBrowser = browserSearch(r.query, off);
        if (!inBrowser) return void voice.speak("What shall I search for?", true).catch(() => {});
        voice.pending = { act: "open_url", target: inBrowser.url, question: inBrowser.question };
        return void voice.speak(inBrowser.question, true).catch(() => {});
      };
      if (off) return askBrowser();
      try {
        const res = await voice.search(r.query, r.weather, r.news, text);
        // The user talked on while it searched: the whole talk is answered when it ends.
        if (voice.turn !== turn) return;
        if (!res.count) return void voice.speak(`The search found nothing for ${r.query}.`, true).catch(() => {});
        return spoken(text, res.facts);
      } catch {
        return askBrowser();
      }
    }
    if (r.do === "picture") {
      // PLAN-VOICE-HANDS 12: made through the user's Cloudflare account, saved in the project, then shown.
      void voice.speak("Making the picture.", false).catch(() => {});
      try {
        const made = await voice.picture(r.prompt, project && !project.missing ? project.path : "");
        // owner 2026-12-22: shown in the work area (the face steps aside for it), outside only with no project
        const rel = project && !project.missing ? relPath(project.path, made.path) : null;
        if (project && rel) {
          if (!layout.state.workVisible) layout.toggleWork();
          await editor.open(project.id, rel);
        } else await voice.pc("open_path", made.path).catch(() => {});
        return void voice.speak("Here it is. It is saved in the project's pictures folder.", true).catch(() => {});
      } catch (e) {
        return void voice.speak(e instanceof Error ? e.message : String(e), true).catch(() => {});
      }
    }
    if (r.do === "research_stop") {
      const stopped = await voice.stopResearch().catch(() => false);
      // The research itself says that it stopped.
      if (!stopped) void voice.speak("No research is under way.", false).catch(() => {});
      return;
    }
    if (r.do === "research") return void research(r.question);
    // PLAN-SELF 5: a settings change or a command on another machine was asked about; the store keeps the question
    // and does it only on the user's clear yes (the next words).
    if (r.do === "setting_change" || r.do === "machine_run") return void voice.speak(r.say, true).catch(() => {});
    // A yes/no question stands only for the next words (a reply that is something else drops it).
    if (await answerAsk(r)) return;
    const asked = voice.pending;
    // PLAN-VOICE-HANDS 30: a plain yes or no to "with the project, or on its own?" names neither: it is asked again
    // (the held reminder or task is never dropped silently, nor taken as a computer action).
    if (r.do === "confirm" && asked?.act === "question" && asked.target === PLACE_ASK && !asked.session) {
      const a = await voice.placeAnswer(text, text);
      return void voice.speak(a.say, a.listen).catch(() => {});
    }
    // A job on the screen keeps its question until it gets a yes or no (or ends): other talk in between leaves it.
    // A worker's approval card and a chat's ask wait too: the question stays until it is answered (here or on the card).
    const waits = asked?.act === "screen" || asked?.act === "approval" || asked?.act === "question";
    if (r.do !== "ignore" && !(waits && r.do !== "confirm" && r.do !== "end")) voice.pending = null;
    if (r.do === "confirm" && asked?.act === "approval") {
      await agent.respond(asked.target, r.yes);
      void voice.speak(r.yes ? "Allowed." : "Declined.", false).catch(() => {});
      return;
    }
    if (r.do === "confirm" && asked?.act === "screen") {
      // V3: the job goes on (or leaves that step) and says so itself.
      try {
        const { taken } = await voice.answerScreen(r.yes);
        if (!taken) void voice.speak("That question has gone; the job ended.", false).catch(() => {});
      } catch (e) {
        void voice.speak(e instanceof Error ? e.message : String(e), false).catch(() => {});
      }
      return;
    }
    // PLAN-VOICE-HANDS 33: "Shall I be the chat's voice?" The words that asked it wait in the box: kept as a draft on the
    // yes, sent on the no (and the voice never asks again for this chat).
    if (r.do === "confirm" && asked?.act === "chat_voice") {
      const f = voice.chatFollow;
      if (!f || f.window !== followKey())
        return void voice.speak("That chat is no longer open.", false).catch(() => {});
      voice.chatFollow = { ...f, voiceOf: r.yes ? "yes" : "declined" };
      voice.logTurn(text, "chat voice", r.yes ? "acting as the chat's voice" : "declined: straight sends");
      // An answer to a question asked with the yes (Windows log 2026-12-23: "yes, but why ...?" was left unanswered).
      if (r.say) void voice.speak(r.say, false).catch(() => {});
      if (r.yes) return void voice.speak(draftSaid(agent.draft), true).catch(() => {});
      return sendBox("Sent to the chat.");
    }
    // A message read back before it went to the chat: on the yes it goes on as the user's words, on the no it is dropped.
    if (r.do === "confirm" && asked?.act === "chat_send") {
      if (r.say) void voice.speak(r.say, false).catch(() => {});
      if (!r.yes) return void voice.speak("OK, not sent. Tell me again what to write.", true).catch(() => {});
      return chatWords(asked.target);
    }
    // PLAN-VOICE-HANDS 26: a task that runs by itself was asked about once; it is added on the yes.
    if (r.do === "confirm" && asked?.act === "add")
      return void voice.speak(await voice.addAnswer(r.yes, text), false).catch(() => {});
    if (r.do === "confirm") {
      if (!asked) return void voice.speak("There was nothing to say yes to.", true).catch(() => {});
      if (!r.yes) return void voice.speak("OK, I left it.", true).catch(() => {});
      try {
        const res = await voice.pc(asked.act as PcAct, asked.target);
        const said =
          asked.act === "open_url" ? "The search is open in your browser." : `Closed ${res.done ?? asked.target}.`;
        void voice.speak(said, false).catch(() => {});
      } catch (e) {
        void voice.speak(e instanceof Error ? e.message : String(e), false).catch(() => {});
      }
      return;
    }
    if (r.do === "pc") return onPc(r);
    if (r.do === "look") {
      // Read-only, no screen (owner 2026-12-05/06): the bar glows with what it is doing, and the whole answer is said.
      void voice.speak(r.say || "Let me look.", false).catch(() => {});
      try {
        const a = await voice.look(r.goal, text);
        // PLAN-VOICE-HANDS 8: the reader found the job needs a change (it can only read): the worker does it.
        if (a.say.startsWith("NEEDS WORK")) {
          if (!project || project.missing) {
            void voice.speak("Open a project first, then ask me again.", false).catch(() => {});
            return;
          }
          const what = a.say.slice("NEEDS WORK".length).trim();
          return onWork({ do: "work", job: what ? `${text} (${what})` : text, why: "code", say: "" }, project.id);
        }
        void voice.speak(a.say, true).catch(() => {});
        voice.history.push({ user: r.goal, said: a.say });
      } catch (e) {
        void voice.speak(e instanceof Error ? e.message : String(e), false).catch(() => {});
      }
      return;
    }
    if (r.do === "screen") {
      // V3: a job on the screen (look, act, look); it tells its steps and asks in words before sending or closing.
      void voice.speak(r.say || "On it. Hands off the mouse for a moment.", false).catch(() => {});
      try {
        await voice.doOnScreen(r.goal, r.skill ?? "");
      } catch (e) {
        void voice.speak(e instanceof Error ? e.message : String(e), false).catch(() => {});
      }
      return;
    }
    if (r.do === "lesson") {
      // K4: Jagnar watches the user do a job; their words become notes, "done" ends it and the steps are written.
      try {
        await voice.startLesson();
        void voice
          .speak(
            r.say ||
              "I am watching. Do it the way you always do, and tell me what you do if you like. Say done when you have finished.",
            false,
          )
          .catch(() => {});
      } catch (e) {
        void voice.speak(e instanceof Error ? e.message : String(e), false).catch(() => {});
      }
      return;
    }
    if (r.do === "note") return;
    if (r.do === "lesson_end") {
      try {
        const res = await voice.endLesson(r.name);
        void voice
          .speak(
            r.say || `Got it: ${res.lines} things noted. I will write the steps and show you the skill to check.`,
            false,
          )
          .catch(() => {});
      } catch (e) {
        void voice.speak(e instanceof Error ? e.message : String(e), false).catch(() => {});
      }
      return;
    }
    if (r.do === "lesson_cancel") {
      await voice.cancelLesson().catch(() => {});
      void voice.speak(r.say || "OK, I dropped that lesson.", false).catch(() => {});
      return;
    }
    if (r.do === "end") {
      // A job on the screen stops with the talk ("stop").
      if (voice.doing) await voice.stopScreen().catch(() => {});
      // The user is done: a short goodbye, then it waits for "Hey Jagnar" again (keep listening ends here too).
      voice.history = [];
      if (voice.status?.settings.stay) await voice.set({ stay: false });
      // Chats the voice runs no longer hold keep listening either.
      voice.keep.userSwitched();
      void voice.speak(r.say, false, undefined, r.tone).catch(() => {});
      return;
    }
    if (r.do === "ignore") {
      // Its own words heard back: listen on as if nothing was heard.
      if (r.own) return void voice.listen(voice.status?.settings.stay ? "stay" : "button").catch(() => {});
      // Keep listening: words not meant for Jagnar are let go and it listens on, saying nothing.
      if (voice.status?.settings.stay) void voice.listen("stay").catch(() => {});
      else void voice.speak("Sorry, I did not catch that.", true).catch(() => {});
      return;
    }
    if (r.do === "go_on") {
      // Carry on with what the user cut off (B2).
      const rest = voice.unsaid;
      voice.unsaid = "";
      void voice.speak(rest || "I had finished.", true).catch(() => {});
      return;
    }
    if (r.do === "answer" || r.do === "fail") {
      // An answer from the warm session was already spoken while it was written (S3).
      if (!(r.do === "answer" && r.spoken))
        void voice.speak(r.say, r.do === "answer", undefined, r.do === "answer" ? r.tone : "").catch(() => {});
      return;
    }
    if (r.do === "app") {
      // A1: done in the app with the same calls its buttons make, then a short confirmation.
      const done = runVoiceAction(r.action);
      void voice.speak(done ? r.say || "Done." : "I cannot open that here.", false).catch(() => {});
      return;
    }
    if (r.do === "read_on" || r.do === "read_off") {
      await voice.set({ read_replies: r.do === "read_on" });
      if (r.do === "read_off") voice.chatFollow = readOff(voice.chatFollow);
      void voice.speak(
        r.do === "read_on"
          ? "OK, I will read the chat's replies aloud."
          : "OK, I will stop reading the chat's replies.",
        false,
      );
      return;
    }
    if (r.do === "read") {
      // The whole reply, read by the app (the model sees only a shortened preview of the chat): code left out, marks
      // and table pipes dropped, nothing cut (Windows log 2026-12-22: a table was read raw).
      const reply = agentReplies().at(-r.back);
      void voice
        .speak(reply ? spokenAnswer(reply, Infinity) : "There is no reply in the chat to read.", false)
        .catch(() => {});
      return;
    }
    // PLAN-VOICE-HANDS 30: the answer to "with the project, or on its own": the held reminder or task is added there.
    if (r.do === "pick" && asked?.act === "question" && asked.target === PLACE_ASK && !asked.session) {
      const a = await voice.placeAnswer(r.answer, text);
      return void voice.speak(a.say, a.listen).catch(() => {});
    }
    // A pick with no chat question read now (it was answered on its card meanwhile).
    if (r.do === "pick") return void voice.speak("There is no question waiting for that now.", false).catch(() => {});
    // A look back at earlier talks is answered inside voice.respond (never reaches here).
    if (r.do === "recall") return;
    // So is a lookup of a project, plan, task, reminder or note by name (PLAN-VOICE-HANDS 23).
    if (r.do === "find") return;
    // A hard question for the paid model is asked and answered inside voice.respond as well.
    if (r.do === "ask") return;
    // PLAN-VOICE-HANDS 26: a note suggestion, a reminder or a task added (or the last one taken back), and said.
    if (r.do === "note_add" || r.do === "remind" || r.do === "task_add" || r.do === "take_back" || r.do === "place") {
      const a = await voice.add(r, text);
      return void voice.speak(a.say, a.listen).catch(() => {});
    }
    if (r.do === "plan") return onPlan(r);
    if (!project || project.missing) {
      void voice.speak("Open a project first, then ask me again.", false);
      return;
    }
    if (r.do === "work") return onWork({ ...r, job: jobToHand(r.job, text) }, project.id);
    // PLAN-VOICE-HANDS 33: acting as the chat's voice: the box is written, read back, sent or the mode stopped.
    if (r.do === "draft" || r.do === "draft_read" || r.do === "draft_send" || r.do === "voice_off") {
      const f = voice.chatFollow;
      if (!f || f.window !== followKey() || f.voiceOf !== "yes")
        return void voice.speak("I am not the chat's voice here now.", false).catch(() => {});
      if (r.do === "voice_off") {
        voice.chatFollow = voiceOff(f);
        const said = f.read
          ? "OK, I am no longer the chat's voice. I still read its answers."
          : "OK, I am no longer the chat's voice.";
        return void voice.speak(said, false).catch(() => {});
      }
      if (r.do === "draft_read")
        return void voice.speak(agent.draft.trim() || "The chat box is empty.", true).catch(() => {});
      if (r.do === "draft_send") {
        if (!agent.draft.trim()) return void voice.speak("The chat box is empty.", true).catch(() => {});
        return sendBox("Sent.");
      }
      agent.draft = r.text;
      return void voice.speak(draftSaid(r.text), true).catch(() => {});
    }
    // PLAN-SELF 5: lookups about Jagnar itself are answered in the store (voice.respond) and never come here.
    if (r.do === "machines" || r.do === "machine_files" || r.do === "help" || r.do === "settings") return;
    // PLAN-VOICE-HANDS J: the first words for a chat go straight in; the next time the voice asks once whether it may act
    // as the chat's voice (the words wait in the box meanwhile); as its voice, words only fill the box.
    // Windows log 2026-12-23: words not plainly the user's own (the voice's wording, or made from a half-heard fragment)
    // are read back and go on only on a yes.
    if (!fromHeard(r.message, text)) {
      const question = chatSendQuestion(r.message);
      voice.pending = { act: "chat_send", target: r.message, question };
      voice.logTurn(text, "chat held", `read back before sending: ${r.message}`);
      return void voice.speak(question, true).catch(() => {});
    }
    return chatWords(r.message);
  }

  /** Words for the chat in this window: sent, asked about first, or written as a draft (by the follow state). */
  async function chatWords(message: string) {
    const go = chatWordsGo(voice.chatFollow, followKey());
    if (go === "draft") {
      agent.draft = withDraft(agent.draft, message);
      return void voice.speak(draftSaid(agent.draft), true).catch(() => {});
    }
    if (go === "ask") {
      agent.draft = withDraft(agent.draft, message);
      voice.pending = { act: "chat_voice", target: CHAT_VOICE_ASK, question: CHAT_VOICE_QUESTION };
      return void voice.speak(CHAT_VOICE_QUESTION, true).catch(() => {});
    }
    agent.draft = message;
    await sendBox("Sent to the chat.");
  }

  /** The chat box sent by the voice: keep listening holds while the chat answers, and its answers are read. */
  async function sendBox(said: string) {
    // A chat run by voice (words passed on): keep listening holds while it answers (owner 2026-12-22).
    await voice.keepJobStart();
    await tick();
    talkTurn = true;
    voice.chatFollow = followAfterSend(voice.chatFollow, followKey());
    composer?.requestSubmit();
    void voice.speak(said, false).catch(() => {});
  }

  // A finished turn's reply is read aloud when reading is on (the main window's chat only, so it is read once).
  $effect(() => {
    const items = agent.items;
    if (running) {
      if (!wasRunning) {
        turnStart = items.length;
        // A chat or job the voice handed over began: it holds keep listening until it ends.
        // The face shows it is busy while it works (owner 2026-12-22).
        if (untrack(() => talkTurn || workTurn)) {
          voiceChat = true;
          voice.chatBegan();
        }
      }
      wasRunning = true;
      return;
    }
    if (!wasRunning) return;
    wasRunning = false;
    untrack(() => {
      const followUp = talkTurn;
      talkTurn = false;
      const handed = workTurn;
      workTurn = false;
      // A chat or job the voice ran ended: the quiet of keep listening counts from now.
      if (followUp || handed) voice.keepJobEnd();
      if (voiceChat) {
        voiceChat = false;
        voice.chatEnded();
      }
      // The paid agent's usage limit, for where the voice's next job goes (Automatic: the free models meanwhile).
      const result = items.at(-1);
      if (result?.kind === "result" && agent.provider.id !== "jagnar")
        voice.paidLimitAt = !result.ok && isLimit(result.text) ? Date.now() : result.ok ? 0 : voice.paidLimitAt;
      if (handed && voice.ready) {
        const reply = items
          .slice(turnStart)
          .reverse()
          .find((i): i is Extract<Item, { kind: "text" }> => i.kind === "text" && !i.live);
        if (reply) lastRead = reply.id;
        void voice
          .speak(
            // The worker was asked to start with a few spoken sentences: those are said, the details stay in the chat.
            reply?.text.split(/\n\s*\n/)[0] ??
              (result?.kind === "result" && !result.ok ? `The job stopped: ${result.text}` : "The job is done."),
            false,
          )
          .catch(() => {});
        return;
      }
      // PLAN-VOICE-HANDS 32: the chat the voice started is followed: each answer it finishes is read by itself (said in
      // short when long, code left out), and the voice listens for the reply.
      const f = voice.chatFollow;
      if (f?.read && f.window === followKey() && voice.ready) {
        const reply = items
          .slice(turnStart)
          .reverse()
          .find((i): i is Extract<Item, { kind: "text" }> => i.kind === "text" && !i.live);
        if (!reply || reply.id === lastRead) return;
        lastRead = reply.id;
        voice.logTurn("", "read the chat's answer", reply.text.slice(0, 200));
        void voice.speak(spokenAnswer(reply.text), true).catch(() => {});
        return;
      }
      if (myWindow !== "main" || !voice.status?.settings.read_replies || !voice.ready) return;
      const reply = items
        .slice(turnStart)
        .reverse()
        .find((i): i is Extract<Item, { kind: "text" }> => i.kind === "text" && !i.live);
      if (!reply || reply.id === lastRead) return;
      lastRead = reply.id;
      void voice.speak(reply.text, followUp).catch(() => {});
    });
  });

  /** Step 57: the system's own recognition while it listens (the helper's listening is followed by its events). */
  let systemDictation: Dictation | null = null;
  let systemHearing = $state(false);

  async function micClick() {
    if (dictating) {
      dictating = false;
      listenFor = null;
      if (systemDictation) {
        systemDictation.stop();
        systemDictation = null;
        return;
      }
      await voice.stop().catch(() => {});
      return;
    }
    if (listenerNow(platform.os) === "system") {
      dictating = true;
      systemHearing = false;
      systemDictation = systemDictate(navigator.language || "en-US", {
        onHearing: () => (systemHearing = true),
        onText: (text) => {
          agent.draft = withWords(agent.draft, text);
          void tick().then(() => agent.input?.focus());
        },
        onDone: () => {
          systemDictation = null;
          systemHearing = false;
          dictating = false;
        },
        onFallback: () => {
          systemDictation = null;
          systemHearing = false;
          void helperDictate();
        },
      });
      if (systemDictation) return;
    }
    await helperDictate();
  }

  async function helperDictate() {
    if (voice.status?.available) {
      dictating = false;
      ui.openSettings("voice");
      return;
    }
    listenFor = { kind: "dictate", window: myWindow };
    dictating = true;
    // As in VS Code: it stops after a short pause (the voice's own pause, 1.5 s unless changed), the voice on or off;
    // the chat's microphone is not the voice and does not touch keep listening or the face (owner 2026-12-22).
    await voice.dictate(`dictate:${myWindow}`).catch((e) => {
      dictating = false;
      agent.error = String(e);
    });
  }
  /** The model at work, as the agent named it (Jagnar's brain names each pick and handover). */
  let working = $derived(currentModel(agent.items));
  /** Messages sent while the agent works that it has not read yet (24r): shown above the box, not in the timeline. */
  /** A waiting message the agent took in only after its turn ended: it is reading it in a turn of its own. */
  let readingNow = $derived(agent.items.some((i) => i.kind === "user" && i.waiting === "turn" && !i.older));
  let waitingMsgs = $derived(
    running
      ? agent.items.filter((i): i is Extract<Item, { kind: "user" }> => i.kind === "user" && !!i.waiting && !i.older)
      : [],
  );
  /** The conversation as timeline rows: look-around steps grouped, long runs folded. */
  let rows = $derived(
    timelineRows(
      waitingMsgs.length
        ? agent.items.filter((i) => !(i.kind === "user" && waitingMsgs.includes(i)))
        : running || !session
          ? agent.items
          : settleTools(agent.items),
    ),
  );

  /**
   * Long chats stay light (24n): a chat opened shows its newest rows only; "Show earlier" adds more above, keeping the
   * reader's place, and search shows them all. The first row shown is fixed once the chat has rows, so new activity
   * adds below and never moves what is being read.
   */
  const ROWS_SHOWN = 120;
  let firstShown = $state<number | null>(null);
  // The other chat's items stay until the chosen one's arrive: the window is set from the first new list after it.
  let itemsAtSelect: Item[] | null = null;
  $effect(() => {
    void agent.selectedId;
    untrack(() => {
      firstShown = null;
      itemsAtSelect = agent.items;
    });
  });
  $effect(() => {
    const n = rows.length;
    const now = agent.items;
    untrack(() => {
      if (firstShown === null && n && now !== itemsAtSelect) firstShown = Math.max(0, n - ROWS_SHOWN);
    });
  });
  let shownRows = $derived(firstShown && firstShown < rows.length ? rows.slice(firstShown) : rows);
  async function showEarlier(all = false) {
    if (!firstShown && !agent.olderLeft) return;
    const before = scroller ? scroller.scrollHeight - scroller.scrollTop : 0;
    if (firstShown) firstShown = all ? 0 : Math.max(0, firstShown - ROWS_SHOWN);
    // All read rows shown: the part above is read from the core (PLAN-LIVE-VIEW step 2), its last rows shown.
    if (all || !firstShown) {
      const had = rows.length;
      await agent.loadOlder(all);
      firstShown = all ? 0 : Math.max(0, rows.length - had - ROWS_SHOWN);
    }
    await tick();
    if (scroller) scroller.scrollTop = scroller.scrollHeight - before;
  }

  /**
   * The chat follows new activity only while the reader is at the bottom; scrolled up to read, the place is kept while
   * the agent goes on, and "New activity" brings them back down. Another chat, or a message sent, goes to the bottom.
   */
  let follow = $state(true);
  let newBelow = $state(false);
  let shownChat: string | null | undefined = undefined;
  /** The reader's own scrolling: only that stops the following (a scroll the page makes by itself does not). */
  const reader = new ReaderInput();
  const readerInput = () => reader.mark(performance.now());
  function onScroll() {
    if (!scroller) return;
    const gap = scroller.scrollHeight - scroller.scrollTop - scroller.clientHeight;
    const atBottom = gap < NEAR_BOTTOM_PX;
    follow = followAfterScroll(follow, gap, reader.recent(performance.now()));
    // Following, and the page moved by itself (another chat pulled in, an image grown): back to the bottom.
    if (follow && !atBottom) scroller.scrollTop = scroller.scrollHeight;
    if (atBottom) newBelow = false;
    // Scrolled up to the top: the earlier part comes in above, the place kept.
    if (scroller.scrollTop < 40 && !atBottom && !firstShown && agent.olderLeft && !agent.loadingOlder)
      void showEarlier();
  }
  function toBottom() {
    follow = true;
    newBelow = false;
    if (scroller) scroller.scrollTop = scroller.scrollHeight;
  }
  // A row that grows in place (a tool card's output or screenshot coming in, a card opened) keeps a following chat
  // at the bottom.
  $effect(() => {
    const el = scroller;
    if (!el) return;
    return followGrowth(el, () => {
      // Grown by the reader's own doing ("Show all", a card opened): their place stays, so they read it from its top.
      if (!reader.recent(performance.now())) return follow;
      if (el.scrollHeight - el.scrollTop - el.clientHeight >= NEAR_BOTTOM_PX) follow = false;
      return false;
    });
  });
  // An image in the chat loads after the chat was placed and makes it taller: a following chat stays at the bottom.
  $effect(() => {
    const el = scroller;
    if (!el) return;
    const loaded = (e: Event) => {
      if (follow && e.target instanceof HTMLImageElement) el.scrollTop = el.scrollHeight;
    };
    el.addEventListener("load", loaded, true);
    // The reader's own scrolling (see onScroll); a scroll bar held down counts until it is let go.
    const held = () => {
      reader.held = true;
      readerInput();
    };
    const inputs = ["wheel", "touchmove", "keydown"] as const;
    for (const k of inputs) el.addEventListener(k, readerInput, { passive: true });
    el.addEventListener("pointerdown", held);
    return () => {
      el.removeEventListener("load", loaded, true);
      for (const k of inputs) el.removeEventListener(k, readerInput);
      el.removeEventListener("pointerdown", held);
    };
  });
  /** The last item when the chat was last placed: earlier parts read in above it are no new activity. */
  let lastSeen: string | undefined = undefined;
  $effect(() => {
    void agent.items.length;
    const last = agent.items[agent.items.length - 1] as { id: string; text?: string } | undefined;
    // Text streaming into the last message grows it without a new item.
    void last?.text?.length;
    if (agent.selectedId !== shownChat) {
      shownChat = agent.selectedId;
      follow = true;
      newBelow = false;
    }
    const now = `${last?.id}:${last?.text?.length ?? 0}`;
    const below = now !== lastSeen;
    lastSeen = now;
    tick().then(() => {
      if (!scroller) return;
      if (follow) scroller.scrollTop = scroller.scrollHeight;
      else if (below) newBelow = true;
    });
  });

  async function send(event?: SubmitEvent) {
    event?.preventDefault();
    // While the agent works the message joins the task: the agent reads it before its next step.
    if (!project || !agent.draft.trim()) return;
    const text = agent.draft;
    agent.draft = "";
    toBottom();
    // The step a plan run is working on now: the user is watching and guides it.
    const step =
      runner.sessionId && runner.sessionId === session?.id
        ? runner.run?.steps.find((s) => s.status === "running")
        : null;
    // A step the last run stopped at: writing in its session is a chat with the agent (questions, decisions, fixes);
    // the run goes on only on the owner's word: "continue" and the like, or a yes to the agent's resume question.
    const stopped = !step && session && !running ? runner.stoppedAt(project.id, session.id) : null;
    if (stopped && session) {
      if (looksSecret(text)) {
        await runner.addPrivate(project.id, stopped.file, text);
        agent.notice(
          `Kept as a private detail for this plan (in ${credentialStoreLabel(platform.os)}, not sent to the chat): every later step gets it. Say "continue" when the run should go on.`,
        );
        return;
      }
      const lastReply = [...agent.items].reverse().find((i): i is Extract<Item, { kind: "text" }> => i.kind === "text");
      const goOn =
        !agent.attachments.length &&
        (isGoOnOrder(text) || (isYes(text) && !!lastReply && askedToResume(lastReply.text)));
      if (goOn && (await runner.resumeFrom(project, session.id, text.trim()))) {
        agent.notice(`The plan run goes on from step ${stopped.number}, in this session.`);
        return;
      }
      // F54: the plan agent reads the words by their meaning: a plan change becomes a card to confirm (a yes or no
      // answers the card waiting); words about the stopped step itself stay in this chat, as before.
      if (!agent.attachments.length) {
        const said = await runner.sayAfterRun(project.id, session.id, text.trim(), true).catch(() => null);
        if (said) {
          agent.showOwn(text.trim());
          agent.notice(afterRunNotice(said.kind, said.text));
          return;
        }
      }
      // The plan's logins come along (hidden; masked where stored): this chat may be a new session that lacks them.
      const note = stoppedChatNote(stopped.number, stopped.file) + (await runner.privateFor(project.id, session.id));
      if (!(await agent.send(project.id, text, note))) agent.draft = text;
      return;
    }
    if (step && isStopOrder(text)) {
      runner.stop();
      agent.notice("You said stop: the plan run stops here. Run it again to go on.");
      return;
    }
    if (step && looksSecret(text)) {
      const asSecret = await ask(
        `This looks like a login or password. It will be kept for this plan, so every later step and run of it has it (in ${credentialStoreLabel(platform.os)}). Better still: a project secret reaches every step and the tests as an environment variable, without any model seeing it.`,
        {
          title: "A password in the chat",
          kind: "warning",
          okLabel: "Open project secrets",
          cancelLabel: "Use it for this plan",
        },
      );
      if (asSecret) {
        agent.draft = text;
        ui.settingsFor = project.id;
        return;
      }
      if (runner.run) {
        await runner.addPrivate(project.id, runner.run.file, text);
        // The chat and the database get a placeholder; the agent gets the detail in the plan's private block (masked
        // where stored), never as a plain message and never through the model that sorts messages.
        const note =
          "(I gave a private detail for this plan: it is in the private details below.)" +
          guidanceNote(step.number ?? step.title, runner.run.file) +
          (await runner.privateFor(project.id, session?.id ?? ""));
        try {
          await runner.tell(project.id, note);
        } catch (e) {
          agent.draft = text;
          agent.error = errorText(e);
        }
        return;
      }
    }
    if (step) {
      // Files cannot go through the runner: the step's agent would get them outside the run.
      if (agent.attachments.length) {
        agent.draft = text;
        agent.notice(
          "Files cannot be added to a running plan step. Send the message without them, or attach them after the run.",
        );
        return;
      }
      // The runner sorts it first (a note, a rule for the whole plan, a question, a change, stop or pause words) and
      // passes it on as fits; the chat shows the owner's words at once.
      agent.showOwn(text.trim());
      try {
        await runner.message(project.id, text.trim());
      } catch (e) {
        agent.draft = text;
        agent.error = errorText(e);
      }
      return;
    }
    // F54: a session of a run that ended (a step's chat or the plan judge's) talks to the plan's chat: a change
    // becomes a card to confirm, a yes answers the card waiting; the words never reach a plain agent session that
    // would write the plan file by hand. A session of no plan that exists stays a plain chat.
    if (session && !running && !agent.attachments.length) {
      const said = await runner.sayAfterRun(project.id, session.id, text.trim()).catch(() => null);
      if (said) {
        agent.showOwn(text.trim());
        agent.notice(afterRunNotice(said.kind, said.text));
        return;
      }
    }
    if (!(await agent.send(project.id, text))) agent.draft = text;
  }

  function keydown(event: KeyboardEvent) {
    if (mention && mentionChoices.length) {
      const n = mentionChoices.length;
      if (event.key === "ArrowDown" || event.key === "ArrowUp") {
        event.preventDefault();
        mentionSelected = (mentionSelected + (event.key === "ArrowDown" ? 1 : n - 1)) % n;
        return;
      }
      if ((event.key === "Enter" && !event.shiftKey) || event.key === "Tab") {
        event.preventDefault();
        void pickMention(mentionChoices[mentionSelected]);
        return;
      }
      if (event.key === "Escape") {
        event.preventDefault();
        mention = null;
        return;
      }
    }
    // Enter with the menu open puts it away; it never sends a lone "/".
    if (commandsOpen && event.key === "Enter") {
      event.preventDefault();
      commandsOpen = false;
      return;
    }
    if (event.key === "Enter" && !event.shiftKey && !event.isComposing) {
      event.preventDefault();
      send();
    } else if (event.key === "Tab" && event.shiftKey && !running) {
      event.preventDefault();
      agent.cycleMode();
    } else if (commandsOpen && event.key !== "/") {
      // The menu came from typing "/": any other key (space, arrows, Escape, more text) puts it away again.
      commandsOpen = false;
    }
  }

  /** "/" as the whole message opens the menu (read from the text, so every keyboard layout works). */
  function input() {
    findMention();
    if (agent.draft === "/") commandsOpen = true;
  }

  /** What a message attached besides its images (those show as pictures). */
  function otherFiles(item: { attachments?: string[]; images?: { name: string }[] }): string[] {
    return (item.attachments ?? []).filter((n) => !item.images?.some((im) => im.name === n));
  }

  /** Ctrl+V with an image (a screenshot) or copied files: they become attachments; plain text pastes as usual. */
  async function paste(event: ClipboardEvent) {
    const files = clipboardFiles(event.clipboardData);
    if (files.length) event.preventDefault();
    else {
      // lx1: nothing came with the paste (a screen capture on Linux): the picture is read from the clipboard itself.
      if (!pasteMayHoldPicture(event.clipboardData)) return;
      const png = await api.attachments.clipboardImage().catch(() => null);
      if (!png) return;
      files.push(pngFile(png));
    }
    const images = agent.attachments.filter((a) => a.kind === "image").length;
    const got = await pastedAttachments(files, images);
    if (got.attachments.length) agent.attachments = [...agent.attachments, ...got.attachments];
    agent.error = got.errors.join(" ");
  }

  /** Opens a file an agent step worked on, when it is inside the project. */
  /** Right-click on a message: copy it, or quote it in the reply. */
  function messageMenu(e: MouseEvent, text: string, userId = "") {
    const picked = window.getSelection()?.toString() ?? "";
    const own = userId && session && !running;
    contextMenu.show(e, [
      own
        ? [
            { label: "Edit and send again (a branch)", action: () => startEdit(userId, text) },
            { label: "Rewind the files to before this message", action: () => void rewindTo(userId) },
          ]
        : [],
      [
        picked && { label: "Copy the selection", hint: "Ctrl+C", action: () => copyText(picked) },
        { label: "Copy the message", action: () => copyText(text) },
      ],
      [
        {
          label: "Quote in reply",
          action: () => {
            const quote = (picked || text)
              .trim()
              .split("\n")
              .map((l) => `> ${l}`)
              .join("\n");
            agent.draft = `${quote}\n\n${agent.draft}`;
            agent.input?.focus();
          },
        },
      ],
    ]);
  }

  /** Revert from the chat: the step's edits undone in the file, when the file still has them as the step left them. */
  async function revertStep(step: {
    id: string;
    file: string | null;
    edits?: Edit[];
    whole?: boolean;
  }): Promise<string | null> {
    const p = projects.current;
    if (!p || !step.file || !step.edits || step.whole) return "This change cannot be undone from the chat.";
    const rel = agentFileInProject(p.path, step.file);
    if (!rel) return "The file is outside the project.";
    const now = await api.files.read(p.id, rel).catch(() => null);
    if (!now) return "The file could not be read.";
    const back = revertEdits(now.text, step.edits);
    if (back === null)
      return "The file has changed since this step (or the changed text is there more than once), so it is not undone here; Source control can undo it.";
    if (!(await ask(`Undo this change in ${rel}?`, { title: "Revert the change", okLabel: "Revert" }))) return "";
    try {
      await api.files.write(p.id, rel, back, now.hash);
    } catch (e) {
      return errorText(e);
    }
    undone.set(step.id, [{ rel, before: now.text, after: back }]);
    return null;
  }

  /**
   * What an undo replaced (Revert or Rewind), so Redo can put it back exactly; per step id, in this chat only. A file
   * changed again since the undo is left as it is (Redo would overwrite that newer work).
   */
  type Undone = { rel: string; before: string; after: string };
  const undone = new Map<string, Undone[]>();
  /** The last rewind in this chat, offered as Redo above the message box. */
  let rewound = $state<Undone[] | null>(null);
  /** Where the last rewind started (the message's place in the chat): edits from there on are already undone. */
  let rewoundAt = $state<number | null>(null);
  $effect(() => {
    void agent.selectedId;
    untrack(() => {
      undone.clear();
      rewound = null;
      rewoundAt = null;
    });
  });

  /** Writes each file back as it was before the undo; answers what could not be put back. */
  async function putBack(files: Undone[]): Promise<string[]> {
    const p = projects.current;
    if (!p) return ["no project open"];
    const left: string[] = [];
    for (const f of files) {
      const now = await api.files.read(p.id, f.rel).catch(() => null);
      if (!now) left.push(`${f.rel}: could not be read`);
      else if (now.text !== f.after) left.push(`${f.rel}: changed again since the undo`);
      else await api.files.write(p.id, f.rel, f.before, now.hash).catch((e) => left.push(`${f.rel}: ${errorText(e)}`));
    }
    return left;
  }

  async function redoStep(step: { id: string }): Promise<string | null> {
    const files = undone.get(step.id);
    if (!files)
      return "Nothing to put back here (the undo was made before this chat was reopened); Source control can.";
    const left = await putBack(files);
    if (left.length) return `Not put back: ${left.join("; ")}. Source control can.`;
    undone.delete(step.id);
    return null;
  }

  async function redoRewind() {
    const files = rewound;
    if (!files) return;
    rewound = null;
    rewoundAt = null;
    const left = await putBack(files);
    const done = files.length - left.length;
    agent.notice(
      `Put back ${done} file${done === 1 ? "" : "s"} as before the rewind.` +
        (left.length ? ` Not put back: ${left.join("; ")}.` : ""),
    );
  }

  /** Per step id: later steps that changed the same file (counted from the end, once per change of the list). */
  let laterById = $derived(laterChanges(agent.items));
  /** What each finished task changed (24n): files with lines added and removed, under its end line. */
  let changedBy = $derived(turnChanges(agent.items));

  // Edit and resend (24n part 6): the message as changed goes to a new session (a branch) that is told what was said
  // before it; the original session stays as it was. The file changes made from it on can be undone first.
  let editing = $state<{ id: string; text: string; rewind: boolean } | null>(null);
  const indexOfItem = (id: string) => agent.items.findIndex((i) => i.id === id);
  function startEdit(id: string, text: string) {
    editing = { id, text, rewind: false };
  }
  /** File-changing steps from a message on, for the edit box's checkbox. */
  function changesFrom(id: string): { steps: number; files: number } {
    const i = indexOfItem(id);
    if (i < 0) return { steps: 0, files: 0 };
    const r = rewindFrom(agent.items, i);
    return { steps: r.steps, files: r.files.length + r.cannot.length };
  }
  async function resend() {
    const e = editing;
    if (!e || !project || running || !e.text.trim()) return;
    const i = indexOfItem(e.id);
    if (i < 0) return;
    let rewound = false;
    if (e.rewind) {
      const r = await rewindTo(e.id);
      if (r === "cancel") return;
      rewound = r === "done";
    }
    editing = null;
    await agent.branch(project.id, i, e.text.trim(), rewound);
  }
  function editKeys(event: KeyboardEvent) {
    if (event.key === "Escape") {
      event.preventDefault();
      editing = null;
    } else if (event.key === "Enter" && !event.shiftKey && !event.isComposing) {
      event.preventDefault();
      void resend();
    }
  }

  /**
   * Rewind (24n part 6): the Edit/Write steps from a message on undone in their files, newest first, after a preview.
   * A file changed since, or written whole by a step, is left as it is and named.
   */
  async function rewindTo(id: string): Promise<"done" | "cancel" | "nothing"> {
    const p = projects.current;
    const i = indexOfItem(id);
    if (!p || i < 0) return "nothing";
    const plan = rewindFrom(agent.items, i);
    if (!plan.files.length && !plan.cannot.length) {
      agent.notice("No file changes from this message on: nothing to rewind.");
      return "nothing";
    }
    const ready: { rel: string; text: string; hash: string; before: string }[] = [];
    const left = plan.cannot.map((c) => `${agentFileInProject(p.path, c.file) ?? c.file}: ${c.why}`);
    for (const f of plan.files) {
      const rel = agentFileInProject(p.path, f.file);
      if (!rel) {
        left.push(`${f.file}: outside the project`);
        continue;
      }
      const now = await api.files.read(p.id, rel).catch(() => null);
      if (!now) {
        left.push(`${rel}: could not be read`);
        continue;
      }
      const back = rewindText(now.text, f.edits);
      if (back === null) left.push(`${rel}: changed since (or the changed text is there more than once)`);
      else if (back !== now.text) ready.push({ rel, text: back, hash: now.hash, before: now.text });
    }
    if (!ready.length) {
      agent.notice(`Nothing could be rewound here (${left.join("; ")}). Source control can undo it.`);
      return "nothing";
    }
    const message =
      `Undo the changes made from here on in ${ready.length} file${ready.length === 1 ? "" : "s"}?\n\n` +
      ready.map((r) => r.rel).join("\n") +
      (left.length ? `\n\nLeft as they are:\n${left.join("\n")}` : "");
    if (!(await ask(message, { title: "Rewind the files", okLabel: "Undo the changes" }))) return "cancel";
    const failed: string[] = [];
    const written: Undone[] = [];
    for (const r of ready) {
      try {
        await api.files.write(p.id, r.rel, r.text, r.hash);
        written.push({ rel: r.rel, before: r.before, after: r.text });
      } catch (e) {
        failed.push(`${r.rel}: ${errorText(e)}`);
      }
    }
    const done = ready.length - failed.length;
    if (written.length) {
      rewound = written;
      rewoundAt = i;
    }
    agent.notice(
      `Rewound ${done} file${done === 1 ? "" : "s"} to before this point.` +
        (failed.length || left.length ? ` Not undone: ${[...failed, ...left].join("; ")}.` : ""),
    );
    return done ? "done" : "nothing";
  }

  // Export (24n): the conversation as a Markdown file, saved on this computer where the user picks.
  async function exportChat() {
    const s = agent.selected;
    if (!s || !agent.items.length) return;
    const now = new Date();
    const pad = (n: number) => String(n).padStart(2, "0");
    const day = `${now.getFullYear()}-${pad(now.getMonth() + 1)}-${pad(now.getDate())}`;
    const path = await saveDialog({
      title: "Export the conversation",
      defaultPath: exportFileName(s.title, day),
      filters: [{ name: "Markdown", extensions: ["md"] }],
    }).catch(() => null);
    if (!path) return;
    const text = exportMarkdown(
      agent.items,
      s.title,
      `${day} ${pad(now.getHours())}:${pad(now.getMinutes())}`,
      `${agent.provider.name} · ${modelLabel(agent.provider, s.model || agent.model)}`,
      project?.path ?? "",
    );
    try {
      await api.exportSave(/.md$/i.test(path) ? path : `${path}.md`, text);
      agent.notice(`Exported the conversation to ${path}.`);
    } catch (e) {
      agent.notice(errorText(e));
    }
  }

  // Search in the conversation (24n part 6): Ctrl+F in the pane. Groups and folds with a hit open, step cards with a
  // hit show all; the words are marked with the CSS Highlight API (no change to the messages' own markup).
  let searchOpen = $state(false);
  let query = $state("");
  let hitIndex = $state(0);
  let hitCount = $state(0);
  let searchBox = $state<HTMLInputElement>();
  let paneEl = $state<HTMLElement>();
  let hitRanges: Range[] = [];
  /** The words the view last moved to a hit for. */
  let shownFor = "";
  let hitIds = $derived(searchOpen ? new Set(searchItems(agent.items, query)) : new Set<string>());
  async function openSearch() {
    searchOpen = true;
    await showEarlier(true);
    const picked = window.getSelection()?.toString().trim() ?? "";
    if (picked && !picked.includes("\n")) query = picked;
    await tick();
    searchBox?.focus();
    searchBox?.select();
  }
  function closeSearch() {
    searchOpen = false;
    query = "";
    clearHighlights();
    agent.input?.focus();
  }
  function clearHighlights() {
    hitRanges = [];
    hitCount = 0;
    if (typeof CSS !== "undefined" && "highlights" in CSS) {
      CSS.highlights.delete("chat-hit");
      CSS.highlights.delete("chat-hit-now");
    }
  }
  function markHits() {
    const q = query.trim();
    if (!searchOpen || !q || !scroller) return clearHighlights();
    const ranges: Range[] = [];
    const walker = document.createTreeWalker(scroller, NodeFilter.SHOW_TEXT);
    for (let n = walker.nextNode(); n; n = walker.nextNode()) {
      const node = n as Text;
      for (const at of matchesIn(node.data, q)) {
        const r = document.createRange();
        r.setStart(node, at);
        r.setEnd(node, at + q.length);
        ranges.push(r);
      }
    }
    hitRanges = ranges;
    hitCount = ranges.length;
    if (hitIndex >= hitCount) hitIndex = 0;
    if (typeof CSS !== "undefined" && "highlights" in CSS && typeof Highlight !== "undefined")
      CSS.highlights.set("chat-hit", new Highlight(...ranges));
    showHit(false);
  }
  function showHit(scroll = true) {
    const r = hitRanges[hitIndex];
    if (typeof CSS !== "undefined" && "highlights" in CSS && typeof Highlight !== "undefined") {
      if (r) CSS.highlights.set("chat-hit-now", new Highlight(r));
      else CSS.highlights.delete("chat-hit-now");
    }
    if (r && scroll) r.startContainer.parentElement?.scrollIntoView({ block: "center" });
  }
  function nextHit(d: number) {
    if (!hitCount) return;
    hitIndex = (hitIndex + d + hitCount) % hitCount;
    showHit();
  }
  function searchKeys(event: KeyboardEvent) {
    if (event.key === "Escape") {
      event.preventDefault();
      closeSearch();
    } else if (event.key === "Enter") {
      event.preventDefault();
      nextHit(event.shiftKey ? -1 : 1);
    }
  }
  // Rows holding a hit open, so the hit can show.
  $effect(() => {
    if (!hitIds.size) return;
    const extra = rowsToOpen(rows, hitIds);
    untrack(() => {
      if (extra.some((id) => !opened.has(id))) opened = new Set([...opened, ...extra]);
    });
  });
  // Marked again when the words, the conversation or what is open change; the first hit is shown.
  $effect(() => {
    void hitIds;
    void opened;
    void agent.items.length;
    const typed = query;
    tick().then(() => {
      markHits();
      // Only new words move the view to the first hit; lines arriving while searching do not.
      if (typed !== shownFor) {
        shownFor = typed;
        if (typed && hitCount) showHit();
      }
    });
  });
  $effect(() => {
    void query;
    hitIndex = 0;
  });
  // Ctrl+F while the pane has the focus (the editor keeps its own find).
  function windowKeys(event: KeyboardEvent) {
    if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "f" && !event.shiftKey && !event.altKey) {
      if (paneEl?.contains(document.activeElement) || paneEl?.matches(":hover")) {
        event.preventDefault();
        void openSearch();
      }
    }
  }

  function openFile(file: string | null) {
    if (!file || !project) return;
    const rel = agentFileInProject(project.path, file);
    if (rel) editor.open(project.id, rel);
  }

  /** What a "without asking" approval covers, in words: all file changes together, otherwise the tool. */
  function kindOf(tool: string): string {
    if (["Edit", "Write", "MultiEdit", "NotebookEdit"].includes(tool)) return "file changes";
    if (tool === "Bash" || tool === "PowerShell") return "commands (risky ones still ask)";
    return tool;
  }
</script>

<svelte:window
  onkeydown={windowKeys}
  onpointerup={() => {
    if (!reader.held) return;
    reader.held = false;
    readerInput();
  }}
  onpointercancel={() => (reader.held = false)}
/>

<section class="agent-pane" aria-label="Agent" bind:this={paneEl}>
  {#if searchOpen}
    <div class="search-bar" role="search">
      <Search size={13} />
      <input
        type="text"
        placeholder="Find in the conversation"
        aria-label="Find in the conversation"
        bind:value={query}
        bind:this={searchBox}
        onkeydown={searchKeys}
      />
      <span class="dim count">{query.trim() ? (hitCount ? `${hitIndex + 1} of ${hitCount}` : "no match") : ""}</span>
      <button type="button" title="Previous (Shift+Enter)" aria-label="Previous match" onclick={() => nextHit(-1)}
        ><ChevronUp size={13} /></button
      >
      <button type="button" title="Next (Enter)" aria-label="Next match" onclick={() => nextHit(1)}
        ><ChevronDown size={13} /></button
      >
      <button type="button" title="Close (Esc)" aria-label="Close the search" onclick={closeSearch}
        ><XIcon size={13} /></button
      >
    </div>
  {/if}
  <div class="conversation-wrap">
    <!-- Step 54: the chat's own text size, kept by this device. -->
    <div class="text-size" role="group" aria-label="Chat text size and reading aloud">
      <!-- Step 56: reads the last answer with the window's own speech; pressed again it stops. -->
      <button
        type="button"
        class:on={readAloud.speaking}
        title={!readAloud.available
          ? "This system gives the window no speech"
          : readAloud.speaking
            ? "Stop reading"
            : readAloud.error || "Read the last answer aloud"}
        aria-label={readAloud.speaking ? "Stop reading" : "Read the last answer aloud"}
        aria-pressed={readAloud.speaking}
        disabled={!readAloud.available || (!readAloud.speaking && !lastAnswer(agent.items).trim())}
        onclick={() => readAloud.toggle(lastAnswer(agent.items))}
        >{#if readAloud.speaking}<Square size={12} />{:else}<Volume2 size={12} />{/if}</button
      >
      <button
        type="button"
        title="Smaller chat text"
        aria-label="Smaller chat text"
        disabled={chatTextSize.smallest}
        onclick={() => chatTextSize.step(-1)}><Minus size={12} /></button
      >
      <button
        type="button"
        title="Bigger chat text"
        aria-label="Bigger chat text"
        disabled={chatTextSize.biggest}
        onclick={() => chatTextSize.step(1)}><Plus size={12} /></button
      >
    </div>
    <div class="conversation" style:zoom={chatTextSize.value} bind:this={scroller} onscroll={onScroll}>
      <!-- o2a-1: a new user is offered the sign-in and free AI before any project; adding one comes after. -->
      {#if gate.signedIn === false && agent.items.length === 0}
        <!-- O1 (f): the agent chat needs a (free) account; the first thing a new user is offered. -->
        <div class="empty">
          <div class="badge" aria-hidden="true"><Bot size={18} /></div>
          <h2>Sign in to use the agent chat</h2>
          <p>
            A free Jagnar account turns on the agent chat, plan runs and your other machines. The code editor works
            without it.
          </p>
          <button type="button" class="setup" disabled={account.waiting} onclick={signInHere}
            >{account.waiting ? "Waiting for the browser…" : "Sign in"}</button
          >
          {#if account.waiting}
            <button type="button" class="link" onclick={() => account.cancel()}>Cancel</button>
          {/if}
        </div>
      {:else if (agent.provider.id === "claude-code" && agent.info && !agent.info.available) || (agent.provider.id === "jagnar" && !settings.value.brain.models.length)}
        <div class="empty">
          <div class="badge" aria-hidden="true"><Bot size={18} /></div>
          <h2>Get AI help for free</h2>
          <p>
            Jagnar's own agent works without a paid plan: with a model on this computer (Jagnar suggests one that fits)
            or free models from OpenRouter. It takes a few steps.
          </p>
          <button type="button" class="setup" onclick={setUpFreeAi}>Set up free AI</button>
          {#if agent.provider.id === "claude-code"}
            <p class="small">
              Have Claude Code? Install it and make sure the <code>claude</code> command works in a terminal.
            </p>
          {/if}
        </div>
      {:else if !project}
        <div class="empty">
          <div class="badge" aria-hidden="true"><Bot size={18} /></div>
          <h2>Add a project first</h2>
          <p>Use the + next to Projects in the sidebar to add a folder. Then ask Jagnar to work on it.</p>
        </div>
      {:else if project.missing && agent.items.length === 0}
        <div class="empty">
          <div class="badge" aria-hidden="true"><Bot size={18} /></div>
          <h2>{project.name}'s folder is gone</h2>
          <p>Jagnar cannot work on it until it knows where the folder is now. Past chats can still be read.</p>
        </div>
      {:else if agent.items.length === 0}
        <div class="empty">
          <div class="badge" aria-hidden="true"><Bot size={18} /></div>
          <h2>{session ? session.title : "New session"}</h2>
          <p>
            Ask Jagnar to work on {project.name}. Steps and results show here; changes wait for your approval unless you
            allow them.
          </p>
        </div>
      {:else}
        {#if firstShown}
          <button type="button" class="link earlier" onclick={() => showEarlier()}
            >Show {Math.min(firstShown, ROWS_SHOWN)} earlier{firstShown > ROWS_SHOWN
              ? " (" + firstShown + " read)"
              : ""}</button
          >
        {:else if agent.olderLeft}
          <button type="button" class="link earlier" disabled={agent.loadingOlder} onclick={() => showEarlier()}
            >{agent.loadingOlder ? "Reading earlier messages…" : "Show earlier"}</button
          >
        {/if}
        {#each shownRows as item (item.id)}{@render row(item)}{/each}
        {#if running}<div class="notice info working">
            <LoaderCircle size={12} class="spin" /> Working…{working ? ` · ${working}` : ""}
          </div>{/if}
      {/if}
      {#each agent.errors.slice(-3) as e, i (i)}<div class="notice error">{e}</div>{/each}
      <!-- ce1: a link error shows only while the link is gone and no reconnect notice says so. -->
      {#if shownError(agent.error)}<div class="notice error">{shownError(agent.error)}</div>{/if}
      {#if newBelow && !follow}
        <button type="button" class="new-below" onclick={toBottom} title="Go down to the latest">↓ New activity</button>
      {/if}
    </div>
  </div>

  {#if session && agent.grants.length}
    <div class="grants">
      Allowed without asking: {agent.grants
        .map(
          (g) =>
            `${g.group === "edits" ? "file changes" : g.group}${g.secondsLeft === null ? "" : ` (${Math.ceil(g.secondsLeft / 60)} min)`}`,
        )
        .join(", ")}
      <button type="button" class="link" onclick={() => agent.forgetGrants()}>Ask again</button>
    </div>
  {/if}
  {#if session}
    {@const live = agent.turnUsage?.sessionId === session.id ? agent.turnUsage : null}
    {@const limit = agent.contextLimit}
    <div
      class="usage"
      title={`Tokens sent (including cache writes) over all of this session's model calls; in brackets the context now (what the last model call read) against the handover limit it follows, where the session hands over. Then tokens read from cache, tokens received, and cost${live ? ". The running turn is counted as it goes; its cost comes when it ends" : ""}`}
    >
      in {formatTokens(session.input_tokens + (live?.inn ?? 0))}{#if agent.context > 0}{" "}<span
          class="ctx"
          class:near={limit !== null && agent.context >= limit * 0.9}
          >({formatTokens(agent.context)}{limit !== null ? `/${formatTokens(limit)}` : ""})</span
        >{/if} · cache {formatTokens(session.cache_read_tokens + (live?.cache ?? 0))} · out {formatTokens(
        session.output_tokens + (live?.out ?? 0),
      )}
      · {formatCost(session.cost_usd)}{live ? " +…" : ""} · {(session.duration_ms / 1000).toFixed(0)} s{working
        ? ` · ${working}`
        : ""}
    </div>
  {/if}

  {#if agent.reopened && agent.reopened.id === agent.selectedId && !agent.handover && settings.value.chatHandover.when === "auto"}
    <div class="reopen-line" role="status">
      Starred chat, {tokensK(agent.reopened.was)} of context · your next message goes on in a fresh session from a
      {agent.reopened.note === null ? "handover note" : "kept note"}
    </div>
  {:else if agent.reopened && agent.reopened.id === agent.selectedId && !agent.handover}
    {@const r = agent.reopened}
    <div class="handover-bar reopen" role="status">
      {#if r.note === null}
        <span
          >Starred chat, {tokensK(r.was)} of context. Your next message starts a fresh session from a handover note (written
          once now) instead of re-reading all of it.</span
        >
        <span class="handover-actions">
          <button
            type="button"
            class="link"
            title="The old session writes its note now; you can read and change it before you send"
            onclick={() => agent.handOver(true)}>Write the note now</button
          >
          <button
            type="button"
            class="link"
            title="The old session goes on and re-reads its whole context at each step"
            onclick={() => agent.resumeAsItWas()}>Resume as it was</button
          >
        </span>
      {:else}
        <span>Your next message starts a fresh session from this note. Change it if anything is wrong or missing.</span>
        <span class="handover-actions">
          <button type="button" class="link" onclick={() => agent.resumeAsItWas()}>Resume as it was</button>
        </span>
        <textarea
          class="reopen-note"
          rows="8"
          aria-label="Handover note"
          value={r.note}
          oninput={(e) => agent.editReopenNote(e.currentTarget.value)}></textarea>
      {/if}
    </div>
  {/if}

  {#if agent.offer && !agent.handover}
    <div class="handover-bar" role="status">
      <span
        >This chat is heavy ({tokensK(agent.context)} of context): each step re-reads it all. Hand over to a new session now?</span
      >
      <span class="handover-actions">
        <button
          type="button"
          class="link"
          title="The agent finishes the edit in hand and writes a note; a new session goes on from it in this chat"
          onclick={() => agent.handOver()}>Hand over now</button
        >
        <button type="button" class="link" onclick={() => agent.notNow()}>Not now</button>
        <button
          type="button"
          class="link"
          title="This chat never offers a handover again (Settings, Agents, Chat handover is for all chats)"
          onclick={() => agent.handoverOffForChat()}>Never in this chat</button
        >
      </span>
    </div>
  {/if}
  {#if rewound}
    <div class="handover-bar" role="status">
      <span>Rewound {rewound.length} file{rewound.length === 1 ? "" : "s"}.</span>
      <span class="handover-actions">
        <button
          type="button"
          class="link"
          title="Put the files back as they were before the rewind"
          onclick={redoRewind}>Redo</button
        >
        <button type="button" class="link" onclick={() => (rewound = null)}>Dismiss</button>
      </span>
    </div>
  {/if}
  {#if waitingMsgs.length}
    <div class="waiting" aria-live="polite">
      <div class="waiting-head">
        <span
          >{agent.handover
            ? "Waiting · goes to the new session once the handover is done"
            : readingNow
              ? "Reading it now · the turn had ended, so it started a turn of its own"
              : `Waiting · the agent reads ${waitingMsgs.length === 1 ? "it" : "them"} after the current step`}</span
        >
        <!-- Only while a message still waits behind the step in hand: stopping a turn that reads it would undo it. -->
        {#if session && session.agent !== "jagnar" && !agent.handover && waitingMsgs.some((m) => m.waiting === "held" || m.waiting === "sent")}
          <button
            type="button"
            class="link"
            disabled={agent.interrupting}
            title="Ends the command in hand and the agent's turn (like Esc in Claude Code); the session stays and reads your message next"
            onclick={() => agent.interrupt()}
            >{agent.interrupting ? "Stopping…" : "Stop this command, read my message now"}</button
          >
        {/if}
      </div>
      {#each waitingMsgs as m (m.id)}
        <div class="waiting-row">
          <div
            class="waiting-msg"
            title={m.waiting === "held"
              ? m.text
              : `${m.text}

With the agent now: a message it has cannot be taken back.`}
          >
            {m.text}
          </div>
          {#if m.waiting === "held"}
            <span class="waiting-actions">
              <span class="hold">sends in a few seconds</span>
              <button type="button" class="link" onclick={() => agent.sendHeld(m.id)}>Send now</button>
              <button
                type="button"
                class="link"
                title="Drop it: the agent never sees it"
                onclick={() => agent.dropHeld(m.id)}>Don't send</button
              >
            </span>
          {:else if m.waiting === "turn" && session && session.agent !== "jagnar"}
            <span class="waiting-actions">
              <button
                type="button"
                class="link"
                disabled={agent.interrupting}
                title="The agent already has it: this stops the turn it started for it, and your next message tells the agent to leave it"
                onclick={() => agent.withdraw(m.id)}>Don't send</button
              >
            </span>
          {/if}
        </div>
      {/each}
    </div>
  {/if}
  <form class="composer" class:dropping onsubmit={send} bind:this={composer}>
    {#if mention && project}
      <MentionPicker
        projectId={project.id}
        query={mention.query}
        bind:selected={mentionSelected}
        bind:choices={mentionChoices}
        onpick={pickMention}
      />
    {/if}
    {#if dropping}<div class="drop-hint">Drop to add: images are attached, project files mentioned</div>{/if}
    {#if agent.attachments.length}
      <div class="chips pending">
        {#each agent.attachments as f, i (i)}
          {#if f.kind === "image"}
            <span class="pic">
              <ChatImage image={{ name: f.name, src: `data:${f.mediaType};base64,${f.data}` }} size={64} />
              <button
                type="button"
                class="drop"
                title="Remove {f.name}"
                aria-label="Remove {f.name}"
                onclick={() => (agent.attachments = agent.attachments.filter((_, j) => j !== i))}>×</button
              >
            </span>
          {:else}
            <span class="chip" title={f.name}
              >{f.kind === "page" ? "🌐" : "📄"}
              {f.name}<button
                type="button"
                aria-label="Remove {f.name}"
                onclick={() => (agent.attachments = agent.attachments.filter((_, j) => j !== i))}>×</button
              ></span
            >
          {/if}
        {/each}
      </div>
    {/if}
    <textarea
      bind:value={agent.draft}
      bind:this={agent.input}
      rows="3"
      placeholder={!project
        ? "Add a project first"
        : project.missing
          ? "This project's folder is gone"
          : running
            ? "Add to the task while it works…  (Enter to send; the agent reads it before its next step)"
            : "Ask Jagnar…  (Enter to send, Shift+Enter for a new line)"}
      aria-label="Message to the agent"
      disabled={!project || project.missing}
      onkeydown={keydown}
      oninput={input}
      onpaste={paste}
      oncontextmenu={boxMenu}
      onclick={findMention}
      onkeyup={(e) => ["ArrowLeft", "ArrowRight", "Home", "End"].includes(e.key) && findMention()}
      onblur={() => (mention = null)}></textarea>
    <div class="tools">
      <AttachMenu disabled={!project} />
      <CommandMenu bind:open={commandsOpen} disabled={!project} />
      <span class="spacer"></span>
      {#if session && !agent.onPlanStep}
        <button
          type="button"
          class="star"
          class:on={session.saved}
          title={session.saved ? "Starred: kept under Saved. Click to unstar" : "Star: keep this chat under Saved"}
          aria-label={session.saved ? "Unstar the chat" : "Star the chat"}
          aria-pressed={!!session.saved}
          onclick={() => session && agent.star(session.id, !session.saved)}
        >
          <Star size={13} fill={session.saved ? "currentColor" : "none"} />
        </button>
      {/if}
      <ModePicker disabled={running && !agent.onPlanStep} />
      <button
        type="button"
        class="mic"
        class:on={dictating}
        class:hearing={dictating && (systemHearing || voice.state === "listening")}
        style:--level={dictating && !systemHearing ? voice.level : 0}
        title={dictating
          ? "Listening: what you say goes into the box. Click to stop"
          : "Dictate: say your message, it goes into the box"}
        aria-label={dictating ? "Stop dictating" : "Dictate"}
        aria-pressed={dictating}
        disabled={!project || project.missing}
        onclick={micClick}
      >
        <Mic size={14} />
      </button>
      {#if running}
        <button type="button" class="stop" title="Stop" aria-label="Stop" onclick={() => agent.stop()}>
          <Square size={12} />
        </button>
      {/if}
      <button
        type="submit"
        class="send"
        title={running ? "Send: joins the task, the agent reads it before its next step" : "Send"}
        aria-label="Send"
        disabled={!agent.draft.trim() || !project || project.missing}
      >
        <ArrowUp size={15} />
      </button>
    </div>
  </form>
  <div class="agent-line">
    <button
      type="button"
      class="agent-chip"
      title="Choose the model ({agent.provider.name} · {modelLabel(agent.provider, agent.model)}{agent.provider.efforts
        .length
        ? ` · ${agent.effort}`
        : ''})"
      onpointerdown={(e) => e.stopPropagation()}
      onclick={() => (commandsOpen = !commandsOpen)}
    >
      <span class="badge" style:background={agent.provider.color}>{agent.provider.badge}</span>
      <span>{agent.provider.name}</span>
      <span class="dim model"
        >· {modelLabel(agent.provider, agent.model)}{agent.provider.efforts.length ? ` · ${agent.effort}` : ""}</span
      >
      {#if runner.switchingTo && agent.onPlanStep}
        <span
          class="dim switching"
          title="Switching after the edit in hand: the agent at work finishes it and writes a progress note; the picked model goes on from it"
          >· switching…</span
        >
      {/if}
    </button>
    <button
      type="button"
      class="gear"
      title="Find in the conversation (Ctrl+F)"
      aria-label="Find in the conversation"
      disabled={!agent.items.length}
      onclick={() => (searchOpen ? closeSearch() : openSearch())}
    >
      <Search size={13} />
    </button>
    <button
      type="button"
      class="gear"
      title="Export the conversation (Markdown file)"
      aria-label="Export the conversation"
      disabled={!agent.items.length}
      onclick={exportChat}
    >
      <FileDown size={13} />
    </button>
    <button
      type="button"
      class="gear"
      title="Agent settings and configuration files"
      aria-label="Agent settings"
      onclick={openAgentSettings}
    >
      <Settings2 size={13} />
    </button>
  </div>
</section>

{#snippet row(item: Row)}
  {#if item.kind === "group"}
    <div class="tl">
      <button
        type="button"
        class="group {item.state}"
        aria-expanded={opened.has(item.id)}
        onclick={() => toggle(item.id)}
      >
        <span class="chev" class:open={opened.has(item.id)}><ChevronRight size={12} /></span>
        {#if item.state === "running"}<LoaderCircle size={13} class="spin" />{:else if item.state === "failed"}<CircleX
            size={13}
          />{:else}<Search size={13} />{/if}
        <span>{item.label}</span>
      </button>
      {#if opened.has(item.id)}
        <div class="group-steps">
          {#each item.steps as step (step.id)}<StepCard
              {step}
              onopen={openFile}
              onrevert={revertStep}
              onredo={redoStep}
              onrewind={(s) => void rewindTo(s.id)}
              later={laterById.get(step.id) ?? 0}
              reveal={hitIds.has(step.id)}
            />{/each}
        </div>
      {/if}
    </div>
  {:else if item.kind === "fold"}
    {#if opened.has(item.id)}
      {#each item.rows as inner (inner.id)}{@render row(inner)}{/each}
    {:else}
      <button type="button" class="tl fold" onclick={() => toggle(item.id)}
        >{item.count} earlier step{item.count === 1 ? "" : "s"} · show</button
      >
    {/if}
  {:else if item.kind === "user"}
    {#if editing && editing.id === item.id}
      {@const c = changesFrom(item.id)}
      <div class="user editing">
        <!-- svelte-ignore a11y_autofocus -->
        <textarea
          bind:value={editing.text}
          rows={Math.min(10, Math.max(2, editing.text.split("\n").length))}
          aria-label="The message, changed"
          autofocus
          onkeydown={editKeys}></textarea>
        {#if c.steps && rewoundAt !== null && rewoundAt <= indexOfItem(item.id)}
          <span class="dim">The file changes from here on are already rewound.</span>
        {:else if c.steps}
          <label class="check"
            ><input type="checkbox" bind:checked={editing.rewind} /> Also undo the file changes made from here on ({c.steps}
            step{c.steps === 1 ? "" : "s"} in {c.files} file{c.files === 1 ? "" : "s"})</label
          >
        {/if}
        <div class="edit-actions">
          <span class="dim">Goes to a new session (a branch); this one stays as it is.</span>
          <button type="button" onclick={() => (editing = null)}>Cancel</button>
          <button type="button" class="primary" disabled={!editing.text.trim() || running} onclick={resend}
            >Send as a branch</button
          >
        </div>
      </div>
    {:else}
      <div class="user" role="presentation" oncontextmenu={(e) => messageMenu(e, item.text, item.older ? "" : item.id)}>
        {#if session && !running && !item.during && !item.older}
          <span class="msg-actions">
            <button
              type="button"
              title="Edit and send again, as a branch (this session stays as it is)"
              aria-label="Edit and send again"
              onclick={() => startEdit(item.id, item.text)}><Pencil size={11} /></button
            >
            <button
              type="button"
              title="Rewind the files to before this message (undoes the changes made from here on, after a preview)"
              aria-label="Rewind the files to before this message"
              onclick={() => rewindTo(item.id)}><Undo2 size={11} /></button
            >
          </span>
        {/if}
        {#if item.withdrawn}<span
            class="during"
            title="Its turn was stopped; your next message tells the agent to leave it">Withdrawn</span
          >{:else if item.during}<span
            class="during"
            title="Sent while the agent was working; it reads it before its next step">Added while it worked</span
          >{/if}
        {#if item.withdrawn}<s>{item.text}</s>{:else}{item.text}{/if}
        {#if item.images?.length}
          <div class="chips">
            {#each item.images as image, i (i)}<ChatImage {image} />{/each}
          </div>
        {/if}
        {#if otherFiles(item).length}
          <div class="chips">
            {#each otherFiles(item) as name, i (i)}<span class="chip" title={name}>📎 {name}</span>{/each}
          </div>
        {/if}
        {#if item.at}<span class="time">{clockTime(item.at)}</span>{/if}
      </div>
    {/if}
  {:else if item.kind === "text"}
    {#if item.live}
      {#if !looksLikeCall(item.text)}<div class="text live">{item.text}</div>{/if}
    {:else}
      <!-- Escaped first, then formatted (agent/markdown.ts): the text cannot add HTML of its own. -->
      <!-- eslint-disable-next-line svelte/no-at-html-tags -->
      <div class="text md" onclick={openLink} oncontextmenu={(e) => messageMenu(e, item.text)} role="presentation">
        {@html renderMarkdown(item.text)}
      </div>
      {#if item.at}<span class="time agent">{clockTime(item.at)}</span>{/if}
    {/if}
  {:else if item.kind === "tool"}
    <div class="tl" class:fail={item.state === "failed"}>
      <StepCard
        step={item}
        onopen={openFile}
        onrevert={revertStep}
        onredo={redoStep}
        onrewind={(s) => void rewindTo(s.id)}
        later={laterById.get(item.id) ?? 0}
        reveal={hitIds.has(item.id)}
      />
    </div>
  {:else if item.kind === "thinking"}
    <details class="thinking tl">
      <summary
        ><Brain size={12} />
        {#if item.live}Thinking…{:else}Thinking{/if}</summary
      >
      <div class="thinking-text">{item.text}</div>
    </details>
  {:else if item.kind === "todos"}
    <div class="todos tl" aria-label="To-do list">
      <div class="todos-head">
        <ListChecks size={13} /> To-do · {item.todos.filter((t) => t.status === "completed").length} of {item.todos
          .length} done
      </div>
      <ul>
        {#each item.todos as t, i (i)}
          <li class={t.status}>
            <span class="mark" aria-hidden="true"
              >{#if t.status === "completed"}<CircleCheck size={13} />{:else if t.status === "in_progress"}<LoaderCircle
                  size={13}
                  class="spin"
                />{:else}<Circle size={13} />{/if}</span
            >{t.text}
          </li>
        {/each}
      </ul>
    </div>
  {:else if item.kind === "approval" && item.questions?.length}
    <AgentQuestionCard
      questions={item.questions}
      status={item.state}
      answers={item.answers}
      ended={item.ended}
      onanswer={(answers) => agent.answer(item.id, answers)}
      onskip={() => agent.respond(item.id, false)}
    />
  {:else if item.kind === "approval"}
    <div class="approval {item.state}">
      <div class="approval-head">
        <ShieldQuestion size={15} />
        <span><strong>{item.tool}</strong> · {item.summary}</span>
      </div>
      <pre>{item.detail}</pre>
      {#if item.state === "pending"}
        <div class="approval-actions">
          <button type="button" class="allow" onclick={() => agent.respond(item.id, true)}>Approve</button>
          {#if item.job}
            <!-- A screen act: routine acts go ahead until this job ends; delete, send, post and access still ask. -->
            <button
              type="button"
              title="Also allow routine screen acts (add, submit, close) without asking until this job ends. Deleting, sending, posting, invites, keys, passwords and permissions still ask every time."
              onclick={() => agent.respond(item.id, true, "job")}>Allow for this job</button
            >
          {:else if session?.agent === "jagnar"}
            <!-- Free and local models: a while at a time. -->
            <button
              type="button"
              title="Also allow {kindOf(item.tool)} without asking for {settings.value.approveMinutes} minutes"
              onclick={() => agent.respond(item.id, true, `minutes:${settings.value.approveMinutes}`)}
              >Allow for {settings.value.approveMinutes} min</button
            >
          {:else}
            <!-- A paid agent: for the session. -->
            <button
              type="button"
              title="Also allow {kindOf(item.tool)} without asking until this session ends"
              onclick={() => agent.respond(item.id, true, "session")}>Allow for this session</button
            >
          {/if}
          <button type="button" class="decline" onclick={() => agent.respond(item.id, false)}>Decline</button>
        </div>
      {:else}
        <div class="decision">
          {item.state === "allowed"
            ? item.byJob
              ? "Approved (allowed for this job)"
              : item.auto
                ? "Approved (allowed earlier)"
                : "Approved"
            : item.state === "stopped"
              ? "Stopped by you, not answered"
              : "Declined"}
        </div>
      {/if}
    </div>
  {:else if item.kind === "result"}
    <div class="result" class:failed={!item.ok} class:stopped={item.stopped}>
      {item.stopped
        ? "Stopped by you"
        : item.ok
          ? "Finished"
          : "Stopped with an error"}{` · ${item.seconds.toFixed(1)} s`}{item.text ? ` · ${item.text}` : ""}
      {#if !item.ok && agent.provider.id === "jagnar" && agent.model === "auto" && agent.info?.available && project}
        <button type="button" class="to-auto" onclick={() => project && agent.handToPaid(project.id)}
          >Hand this to {paidAgent()?.name ?? "the paid agent"}</button
        >
      {/if}
      {#if !item.ok && isLimit(item.text) && agent.provider.id !== "jagnar" && settings.value.brain.models.length && project}
        <!-- The paid agent hit its limit: the free models can go on now. -->
        <button type="button" class="to-auto" onclick={() => project && agent.handToFree(project.id)}
          >Continue with free models</button
        >
      {/if}
      {#if !item.ok && item.text.includes("Switch to Auto") && agent.model !== "auto"}
        <!-- The chosen model is the only one used; when it fails, Jagnar core offers to choose again. -->
        <button type="button" class="to-auto" onclick={() => (agent.model = "auto")}>Switch to Auto</button>
      {/if}
    </div>
    {@const changed = changedBy.get(item.id)}
    {#if changed}
      <div class="changed" aria-label="What changed">
        <span class="dim">Changed {changed.length} file{changed.length === 1 ? "" : "s"}:</span>
        {#each changed as c (c.file)}
          <button type="button" class="link" title="Open {c.file}" onclick={() => openFile(c.file)}
            >{(project && agentFileInProject(project.path, c.file)) ?? c.file}</button
          >
          {#if c.written && !c.added && !c.removed}<span class="dim">written</span>{:else}<span class="plus"
              >+{c.added}</span
            >
            <span class="minus">−{c.removed}</span>{/if}
        {/each}
      </div>
    {/if}
  {:else if item.kind === "notice" && item.note}
    <details class="handover-line">
      <summary>{item.text} · <span class="link">{item.noteLabel ?? "the note"}</span></summary>
      <pre class="handover-note">{item.note}</pre>
    </details>
  {:else if item.kind === "notice" && item.waitUntil !== undefined}
    <div class="notice {item.tone}">
      {item.text}
      {#if session}<button type="button" class="link" onclick={() => api.agent.cancelWait(session.id)}
          >Cancel the wait</button
        >{/if}
    </div>
  {:else if item.kind === "notice"}
    <div class="notice {item.tone}">{item.text}</div>
  {/if}
{/snippet}

<style>
  .search-bar {
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 4px 8px;
    border-bottom: 1px solid var(--qx-border);
    color: var(--qx-text-secondary);
  }
  .search-bar input {
    flex: 1;
    min-width: 0;
  }
  .search-bar .count {
    font-size: var(--qx-text-small);
    min-width: 56px;
    text-align: right;
  }
  .search-bar button {
    display: inline-flex;
    padding: 2px;
    background: none;
    border: none;
    color: inherit;
    cursor: pointer;
  }
  :global(::highlight(chat-hit)) {
    background-color: color-mix(in srgb, var(--qx-accent) 35%, transparent);
  }
  :global(::highlight(chat-hit-now)) {
    background-color: var(--qx-accent);
    color: var(--qx-bg-panel);
  }
  .user {
    position: relative;
  }
  .msg-actions {
    position: absolute;
    top: 2px;
    right: 4px;
    display: none;
    gap: 2px;
  }
  .user:hover .msg-actions,
  .user:focus-within .msg-actions {
    display: inline-flex;
  }
  .msg-actions button {
    display: inline-flex;
    padding: 3px;
    border: 1px solid var(--qx-border);
    border-radius: var(--qx-radius-button);
    background: var(--qx-bg-panel);
    color: var(--qx-text-secondary);
    cursor: pointer;
  }
  .msg-actions button:hover {
    color: var(--qx-text);
  }
  .user.editing {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .user.editing textarea {
    width: 100%;
    resize: vertical;
    font: inherit;
  }
  .edit-actions {
    display: flex;
    align-items: center;
    gap: 6px;
  }
  .edit-actions .dim {
    flex: 1;
    font-size: var(--qx-text-small);
  }
  .agent-pane {
    height: 100%;
    display: flex;
    flex-direction: column;
    background: var(--qx-bg-panel);
    border: 1px solid var(--qx-border);
    border-radius: var(--qx-radius-panel);
    /* Visible, so the mode and command menus can open past the pane's edges. */
    overflow: visible;
    position: relative;
    z-index: 2;
  }

  .new-below {
    position: sticky;
    bottom: 0;
    align-self: center;
    margin-top: auto;
    padding: var(--qx-space-1) var(--qx-space-3);
    border-radius: 999px;
    border: 1px solid var(--qx-border);
    background: var(--qx-bg-panel);
    color: var(--qx-text);
    font-size: var(--qx-text-small);
    cursor: pointer;
    box-shadow: 0 2px 8px rgb(0 0 0 / 0.35);
  }
  .conversation-wrap {
    position: relative;
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
  }
  .text-size {
    position: absolute;
    top: 6px;
    right: 10px;
    z-index: 3;
    display: inline-flex;
    gap: 2px;
  }
  .text-size button {
    display: inline-flex;
    padding: 3px;
    border: 1px solid var(--qx-border);
    border-radius: var(--qx-radius-button);
    background: var(--qx-bg-panel);
    color: var(--qx-text-secondary);
    cursor: pointer;
  }
  .text-size button:hover:not(:disabled) {
    color: var(--qx-text);
  }
  .text-size button.on {
    color: var(--qx-accent);
  }
  /* Solid buttons: a faded group let the chat's words show through them. A button that cannot be used now only dims
     its icon. */
  .text-size button:disabled {
    color: color-mix(in srgb, var(--qx-text-secondary) 40%, transparent);
    cursor: default;
  }
  .conversation {
    border-radius: var(--qx-radius-panel) var(--qx-radius-panel) 0 0;
    flex: 1;
    min-height: 0;
    overflow: auto;
    padding: var(--qx-space-4);
    display: flex;
    flex-direction: column;
    gap: var(--qx-space-3);
    user-select: text;
  }

  .empty {
    margin: auto;
    max-width: 300px;
    text-align: center;
  }

  .badge {
    width: 36px;
    height: 36px;
    margin: 0 auto var(--qx-space-3);
    display: grid;
    place-items: center;
    border-radius: var(--qx-radius-card);
    background: var(--qx-bg-raised);
    border: 1px solid var(--qx-border);
    color: var(--qx-text-secondary);
  }

  h2 {
    margin: 0 0 var(--qx-space-1);
    font-size: 14px;
    font-weight: 600;
  }

  .empty p {
    margin: 0;
    color: var(--qx-text-secondary);
  }

  .chips {
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
    margin-top: 6px;
  }

  .chips.pending {
    align-items: center;
    margin: 0 0 6px;
  }

  .pic {
    position: relative;
    display: inline-block;
  }

  .pic .drop {
    position: absolute;
    top: -6px;
    right: -6px;
    display: grid;
    place-items: center;
    width: 18px;
    height: 18px;
    padding: 0;
    border: 1px solid var(--qx-border);
    border-radius: 50%;
    background: var(--qx-bg-raised);
    color: var(--qx-text);
    font-size: 12px;
    line-height: 1;
    cursor: pointer;
  }

  .chip {
    display: inline-flex;
    gap: 4px;
    align-items: center;
    overflow: hidden;
    max-width: 260px;
    padding: 2px 8px;
    border: 1px solid var(--qx-border);
    border-radius: 10px;
    color: var(--qx-text-secondary);
    font-size: 11px;
    white-space: nowrap;
    text-overflow: ellipsis;
  }

  .chip button {
    padding: 0 0 0 2px;
    border: none;
    background: none;
    color: inherit;
    font: inherit;
    cursor: pointer;
  }

  .user {
    align-self: flex-end;
    max-width: 85%;
    padding: var(--qx-space-2) var(--qx-space-3);
    border-radius: var(--qx-radius-card);
    background: var(--qx-bg-raised);
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }

  .text {
    white-space: pre-wrap;
    overflow-wrap: anywhere;
    line-height: 1.55;
  }

  .text.md {
    white-space: normal;
  }

  .text.md :global(p),
  .text.md :global(li.task .box) {
    color: var(--qx-text-secondary);
  }
  .text.md :global(li.task.done .box) {
    color: var(--qx-status-done, #22c55e);
  }
  .text.md :global(ul),
  .text.md :global(ol),
  .text.md :global(pre),
  .text.md :global(blockquote) {
    margin: 0 0 6px;
  }

  .text.md :global(ul),
  .text.md :global(ol) {
    padding-left: 20px;
  }

  .text.md :global(h3),
  .text.md :global(h4),
  .text.md :global(h5),
  .text.md :global(h6) {
    margin: 8px 0 4px;
    font-size: 13px;
  }

  .text.md :global(code) {
    padding: 0 4px;
    border-radius: 4px;
    background: var(--qx-bg-raised);
    font-family: var(--qx-font-mono, monospace);
    font-size: 12px;
  }

  .text.md :global(pre) {
    padding: 6px 8px;
    border-radius: 6px;
    background: var(--qx-bg-raised);
    white-space: pre-wrap;
  }

  .text.md :global(pre code) {
    padding: 0;
    background: none;
  }

  .text.md :global(blockquote) {
    padding-left: 8px;
    border-left: 2px solid var(--qx-border);
    color: var(--qx-text-secondary);
  }

  .text.md :global(a) {
    color: var(--qx-accent);
  }

  /* The timeline: steps sit on a thin line, each with a dot. */
  .tl {
    position: relative;
    margin-left: 16px;
  }

  .tl::before {
    content: "";
    position: absolute;
    top: calc(-1 * var(--qx-space-3));
    bottom: calc(-1 * var(--qx-space-3));
    left: -11px;
    width: 1px;
    background: var(--qx-border);
  }

  .tl::after {
    content: "";
    position: absolute;
    top: 10px;
    left: -14px;
    width: 7px;
    height: 7px;
    border: 1px solid var(--qx-text-muted);
    border-radius: 50%;
    background: var(--qx-bg-panel);
  }

  .tl.fail::after {
    border-color: var(--qx-status-failed);
  }

  .group {
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 3px 0;
    border: 0;
    background: transparent;
    color: var(--qx-text-secondary);
    font: inherit;
    cursor: pointer;
  }

  .group:hover {
    color: var(--qx-text);
  }

  .group.done :global(svg:not(.chev svg)) {
    color: var(--qx-text-muted);
  }

  .group.failed {
    color: var(--qx-status-failed);
  }

  .chev {
    display: flex;
    color: var(--qx-text-muted);
    transition: transform 0.12s;
  }

  .chev.open {
    transform: rotate(90deg);
  }

  .group-steps {
    display: flex;
    flex-direction: column;
    gap: var(--qx-space-1);
    margin-top: var(--qx-space-1);
  }

  .fold {
    align-self: flex-start;
    padding: 2px 0;
    border: 0;
    background: transparent;
    color: var(--qx-accent);
    font: inherit;
    font-size: var(--qx-text-small);
    cursor: pointer;
  }

  .time {
    display: block;
    margin-top: 2px;
    color: var(--qx-text-muted);
    font-size: 10px;
    text-align: right;
    white-space: nowrap;
  }

  .time.agent {
    margin-top: calc(-1 * var(--qx-space-2));
    text-align: left;
  }

  .composer.dropping {
    border-color: var(--qx-accent);
    border-style: dashed;
  }

  .drop-hint {
    padding: 2px 4px 6px;
    color: var(--qx-accent);
    font-size: var(--qx-text-small);
  }

  .thinking {
    color: var(--qx-text-muted);
    font-size: var(--qx-text-small);
  }

  .thinking summary {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    cursor: pointer;
    list-style: none;
  }

  .thinking summary:hover {
    color: var(--qx-text-secondary);
  }

  .thinking-text {
    margin: 4px 0 0 6px;
    padding-left: var(--qx-space-2);
    border-left: 2px solid var(--qx-border);
    font-style: italic;
    line-height: 1.5;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }

  .todos {
    padding: var(--qx-space-2) var(--qx-space-3);
    border: 1px solid var(--qx-border);
    border-radius: var(--qx-radius-card);
    background: var(--qx-bg-panel);
  }

  .todos-head {
    display: flex;
    align-items: center;
    gap: 6px;
    margin-bottom: 4px;
    color: var(--qx-text-secondary);
    font-size: var(--qx-text-small);
  }

  .todos ul {
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .todos li {
    display: flex;
    gap: 6px;
    padding: 2px 0;
    line-height: 1.4;
  }

  .todos .mark {
    display: flex;
    flex: none;
    padding-top: 2px;
    color: var(--qx-text-muted);
  }

  .todos li.completed {
    color: var(--qx-text-muted);
    text-decoration: line-through;
  }

  .todos li.completed .mark {
    color: var(--qx-status-done);
  }

  .todos li.in_progress {
    color: var(--qx-text);
    font-weight: 600;
  }

  .todos li.in_progress .mark {
    color: var(--qx-status-running);
  }

  .approval {
    padding: var(--qx-space-3);
    border: 1px solid color-mix(in srgb, var(--qx-status-waiting) 45%, var(--qx-border));
    border-radius: var(--qx-radius-card);
    background: color-mix(in srgb, var(--qx-status-waiting) 7%, var(--qx-bg-panel));
  }

  .approval.allowed,
  .approval.refused {
    border-color: var(--qx-border);
    background: var(--qx-bg-panel);
  }

  .approval-head {
    display: flex;
    align-items: center;
    gap: var(--qx-space-2);
    color: var(--qx-status-waiting);
  }

  .approval-head span {
    color: var(--qx-text);
  }

  .approval pre {
    max-height: 180px;
    margin: var(--qx-space-2) 0;
    padding: var(--qx-space-2);
    overflow: auto;
    border-radius: 6px;
    background: var(--qx-bg-window);
    color: var(--qx-text-secondary);
    font-size: 12px;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }

  .approval-actions {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px;
  }

  .approval-actions button {
    height: 24px;
    padding: 0 10px;
    border: 1px solid var(--qx-border);
    border-radius: 6px;
    background: transparent;
    color: var(--qx-text);
    font: inherit;
    font-size: 12px;
    white-space: nowrap;
    cursor: pointer;
  }

  .approval-actions button:hover {
    background: var(--qx-bg-raised);
  }

  .approval-actions .allow {
    border-color: transparent;
    background: var(--qx-accent);
    color: #fff;
  }

  .approval-actions .allow:hover {
    background: var(--qx-accent);
    filter: brightness(1.1);
  }

  /* Declining is the quiet choice: text only, pushed to the end. */
  .approval-actions .decline {
    margin-left: auto;
    border-color: transparent;
    color: var(--qx-text-secondary);
  }

  .decision {
    color: var(--qx-text-muted);
    font-size: var(--qx-text-small);
  }

  .result {
    color: var(--qx-status-done);
    font-size: var(--qx-text-small);
  }

  .earlier {
    align-self: center;
    margin: 4px 0 8px;
    font-size: var(--qx-text-small);
  }

  .changed {
    display: flex;
    flex-wrap: wrap;
    gap: 2px 8px;
    align-items: baseline;
    margin-top: 2px;
    font-size: var(--qx-text-small);
  }
  .changed .plus {
    color: var(--qx-status-done);
  }
  .changed .minus {
    color: var(--qx-status-failed);
  }

  .result.failed {
    color: var(--qx-status-failed);
  }

  .result.stopped {
    color: var(--qx-text-muted);
  }

  .notice {
    display: flex;
    align-items: center;
    gap: 6px;
    color: var(--qx-text-muted);
    font-size: var(--qx-text-small);
  }

  .notice.error {
    color: var(--qx-status-failed);
    overflow-wrap: anywhere;
  }

  .usage {
    padding: 0 var(--qx-space-3) var(--qx-space-1);
    color: var(--qx-text-muted);
    font-size: 11px;
    font-variant-numeric: tabular-nums;
  }

  /* Near its handover limit (90% or more). */
  .usage .ctx.near {
    color: var(--qx-warning);
  }

  .composer {
    position: relative;
    margin: 0 var(--qx-space-2) var(--qx-space-2);
    padding: var(--qx-space-2) var(--qx-space-2) var(--qx-space-1);
    background: var(--qx-bg-raised);
    border: 1px solid var(--qx-border);
    border-radius: var(--qx-radius-input);
  }

  .composer:focus-within {
    border-color: color-mix(in srgb, var(--qx-accent) 55%, var(--qx-border));
  }

  textarea {
    width: 100%;
    padding: var(--qx-space-1);
    border: 0;
    background: transparent;
    color: var(--qx-text);
    font: inherit;
    resize: none;
    outline: none;
    user-select: text;
  }

  .waiting {
    margin: 0 var(--qx-space-2) var(--qx-space-1);
    padding: var(--qx-space-1) var(--qx-space-2);
    border: 1px dashed var(--qx-border);
    border-radius: var(--qx-radius-input);
    font-size: var(--qx-text-small);
  }

  .waiting-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--qx-space-2);
    color: var(--qx-text-muted);
    font-size: 11px;
    font-weight: 600;
  }

  .handover-bar {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: var(--qx-space-1) var(--qx-space-2);
    margin: 0 var(--qx-space-2) var(--qx-space-1);
    padding: var(--qx-space-1) var(--qx-space-2);
    border: 1px solid color-mix(in srgb, var(--qx-status-waiting) 45%, var(--qx-border));
    border-radius: var(--qx-radius-input);
    background: color-mix(in srgb, var(--qx-status-waiting) 7%, var(--qx-bg-panel));
    font-size: var(--qx-text-small);
  }

  .handover-actions {
    display: flex;
    gap: var(--qx-space-2);
  }

  .reopen-note {
    flex: 1 1 100%;
    min-height: 6em;
    max-height: 40vh;
    resize: vertical;
    padding: var(--qx-space-1) var(--qx-space-2);
    border: 1px solid var(--qx-border);
    border-radius: var(--qx-radius-input);
    background: var(--qx-bg-window);
    color: var(--qx-text-secondary);
    font-family: var(--qx-font-mono);
    font-size: var(--qx-text-small);
  }

  .reopen-line {
    margin: 0 var(--qx-space-2) var(--qx-space-1);
    padding-top: var(--qx-space-1);
    border-top: 1px solid var(--qx-border);
    color: var(--qx-text-muted);
    font-size: 11px;
  }

  .handover-line {
    margin: var(--qx-space-2) 0;
    padding-top: var(--qx-space-1);
    border-top: 1px solid var(--qx-border);
    color: var(--qx-text-muted);
    font-size: 11px;
  }

  .handover-line summary {
    cursor: pointer;
  }

  .handover-note {
    max-height: 320px;
    overflow: auto;
    margin: var(--qx-space-1) 0 0;
    padding: var(--qx-space-1) var(--qx-space-2);
    border-radius: var(--qx-radius-input);
    background: var(--qx-bg-panel);
    color: var(--qx-text);
    font-family: var(--qx-font-mono, monospace);
    font-size: 11.5px;
    white-space: pre-wrap;
  }

  .waiting-row {
    display: flex;
    align-items: baseline;
    gap: var(--qx-space-2);
  }

  .waiting-actions {
    display: flex;
    flex-shrink: 0;
    align-items: baseline;
    gap: var(--qx-space-2);
    font-size: 11px;
  }

  .waiting-actions .hold {
    color: var(--qx-text-muted);
  }

  .waiting-msg {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    color: var(--qx-text);
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .user .during {
    display: block;
    margin-bottom: 3px;
    color: var(--qx-text-muted);
    font-size: 10.5px;
    font-weight: 600;
    letter-spacing: 0.03em;
  }

  .mic {
    display: grid;
    place-items: center;
    width: 26px;
    height: 26px;
    border: 0;
    border-radius: 50%;
    background: transparent;
    color: var(--qx-text-secondary);
    cursor: pointer;
  }

  .mic:hover:not(:disabled) {
    background: var(--qx-bg-hover, rgba(255, 255, 255, 0.06));
    color: var(--qx-text);
  }

  .mic.on {
    background: color-mix(in srgb, var(--qx-accent, #3b82f6) 25%, transparent);
    color: var(--qx-text);
  }

  .mic.hearing {
    box-shadow: 0 0 0 calc(2px + var(--level) * 6px)
      color-mix(in srgb, var(--qx-status-failed, #ef4444) 45%, transparent);
    transition: box-shadow 0.1s;
  }

  textarea::placeholder {
    color: var(--qx-text-muted);
  }

  .tools {
    display: flex;
    align-items: center;
    gap: 4px;
  }

  .spacer {
    flex: 1;
  }

  .tools button {
    width: 28px;
    height: 28px;
    display: grid;
    place-items: center;
    border: 0;
    border-radius: var(--qx-radius-button);
    background: transparent;
    color: var(--qx-text-secondary);
    cursor: pointer;
  }

  .tools button:hover:not(:disabled) {
    background: var(--qx-bg-panel);
    color: var(--qx-text);
  }

  .tools .send {
    background: var(--qx-text);
    color: var(--qx-bg-window);
    border-radius: 50%;
  }

  .tools .send:disabled {
    background: var(--qx-border);
    color: var(--qx-text-muted);
    cursor: default;
  }

  .tools .star.on {
    color: var(--qx-status-waiting);
  }

  .tools .stop {
    background: var(--qx-status-failed);
    color: #fff;
    border-radius: 50%;
  }

  .agent-line {
    display: flex;
    align-items: center;
    gap: 2px;
    padding: 0 var(--qx-space-2) var(--qx-space-2);
  }

  .agent-chip {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    height: 24px;
    padding: 0 var(--qx-space-2) 0 4px;
    border: 1px solid var(--qx-border);
    border-radius: 999px;
    background: var(--qx-bg-raised);
    color: var(--qx-text-secondary);
    font: inherit;
    font-size: var(--qx-text-small);
    cursor: pointer;
    /* One line always: a narrow pane cuts the model text with "…" instead of wrapping each part into a column. */
    min-width: 0;
    max-width: 100%;
    overflow: hidden;
    white-space: nowrap;
  }

  .agent-chip > span {
    flex-shrink: 0;
  }

  .agent-chip > .model {
    flex-shrink: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .agent-chip > .switching {
    color: var(--qx-accent);
  }

  .agent-chip:hover {
    color: var(--qx-text);
  }

  .agent-chip .badge {
    width: 16px;
    height: 16px;
    margin: 0;
    display: grid;
    place-items: center;
    border: 0;
    border-radius: 50%;
    color: #fff;
    font-size: 9px;
    font-weight: 800;
  }

  .agent-chip .dim {
    color: var(--qx-text-muted);
  }

  .gear {
    width: 24px;
    height: 24px;
    display: grid;
    place-items: center;
    border: 0;
    border-radius: 6px;
    background: transparent;
    color: var(--qx-text-muted);
    cursor: pointer;
  }

  .gear:hover {
    background: var(--qx-bg-raised);
    color: var(--qx-text);
  }

  :global(.spin) {
    animation: spin 1s linear infinite;
  }

  @keyframes spin {
    to {
      transform: rotate(360deg);
    }
  }

  .setup {
    margin-top: 6px;
    padding: 6px 14px;
    border: 0;
    border-radius: var(--qx-radius-button);
    background: var(--qx-accent);
    color: #fff;
    font: inherit;
    cursor: pointer;
  }

  .small {
    font-size: 11px;
  }

  .grants .link {
    padding: 0;
    border: 0;
    background: none;
    color: var(--qx-accent);
    font: inherit;
    cursor: pointer;
  }

  .grants {
    padding: 0 var(--qx-space-3);
    color: var(--qx-text-muted);
    font-size: var(--qx-text-small);
  }

  .to-auto {
    margin-left: 8px;
    padding: 0 8px;
    height: 20px;
    border: 1px solid var(--qx-accent);
    border-radius: 6px;
    background: transparent;
    color: var(--qx-accent);
    font: inherit;
    font-size: 11px;
    cursor: pointer;
  }
</style>
