<script lang="ts">
  /**
   * The questions a run needs answered, with a chat beside them (owner 2026-12-02). Left: the questions, each with
   * its verdict once settled (the ones settled before the talk folded away). Right: a compact chat with its own
   * session: the owner answers in his own words, typed or spoken, one or all at once; it asks back when unclear and
   * writes the verdict under the question. Before a run (the check) and in the Inbox during a run (`single`).
   */
  import { tick } from "svelte";
  import Mic from "@lucide/svelte/icons/mic";
  import Volume2 from "@lucide/svelte/icons/volume-2";
  import VolumeX from "@lucide/svelte/icons/volume-x";
  import SendHorizontal from "@lucide/svelte/icons/send-horizontal";
  import Check from "@lucide/svelte/icons/check";
  import LoaderCircle from "@lucide/svelte/icons/loader-circle";
  import type { Project } from "$lib/api";
  import { errorText } from "$lib/api";
  import { planner } from "$lib/stores/planner.svelte";
  import { voice } from "$lib/stores/voice.svelte";
  import { platform } from "$lib/platform.svelte";
  import { listenerNow, systemDictate, withWords, type Dictation } from "$lib/dictation";
  import { settings } from "$lib/stores/settings.svelte";
  import {
    applyReply,
    chatPrompt,
    nextOpen,
    opening,
    parseChatReply,
    type AskQuestion,
    type ChatLine,
  } from "$lib/plan/askChat";
  import { askToRead } from "$lib/aloudTurn";

  let {
    project,
    questions = $bindable(),
    context,
    model,
    agentId,
    single = false,
    name = "check",
    onverdict,
    autoRead = false,
  }: {
    project: Project;
    questions: AskQuestion[];
    /** What the run is about (plan, steps, what is known), for the session. */
    context: string;
    model: string;
    agentId?: string;
    /** The Inbox: one question, the list is not shown. */
    single?: boolean;
    /** Tells this chat's microphone apart from the others. */
    name?: string;
    onverdict?: (q: AskQuestion) => void;
    /** Owner 2026-12-03: a talk reads aloud by itself only when its place allows it in Settings, Voice (the run panel
     * of the plan on screen, or the Inbox), and only the one in view; otherwise only its speaker button reads. */
    autoRead?: boolean;
  } = $props();

  let talk = $state<ChatLine[]>([]);
  let draft = $state("");
  let thinking = $state(false);
  let error = $state("");
  let showSettled = $state(false);
  let listening = $state(false);
  let box = $state<HTMLTextAreaElement | null>(null);
  let log = $state<HTMLDivElement | null>(null);
  /** Read Jagnar's lines out loud (the speaker button; kept as a setting). */
  /** This talk reads aloud: its speaker button was pressed (this talk only), or Settings allow it here. */
  let clicked = $state(false);
  /** Its speaker button turned it off (also when Settings would read it). */
  let muted = $state(false);
  const aloud = $derived(!muted && (clicked || autoRead));

  let open = $derived(questions.filter((q) => !q.verdict));
  let settledBefore = $derived(questions.filter((q) => q.verdict && q.settledBefore));
  let shown = $derived(questions.filter((q) => !q.settledBefore || !q.verdict));

  function say(text: string, quiet = false) {
    talk = [...talk, { who: "jagnar", text }];
    if (aloud && text && !quiet) void voice.speak(text, false).catch(() => {});
    void tick().then(() => log?.scrollTo({ top: log.scrollHeight }));
  }

  // The first line: how many things, and the first (read aloud when the speaker is on).
  let started = false;
  $effect(() => {
    if (started) return;
    started = true;
    // Read aloud only once it is in view and the topmost talk in view (aloudTurn.ts), never all talks at once.
    say(opening(questions, single), true);
  });

  let root = $state<HTMLDivElement | null>(null);
  $effect(() => {
    const el = root;
    if (!el || !autoRead || typeof IntersectionObserver === "undefined") return;
    let done = false;
    const seen = new IntersectionObserver(
      (entries) => {
        if (done || !entries.some((e) => e.isIntersecting)) return;
        done = true;
        seen.disconnect();
        const first = talk.find((l) => l.who === "jagnar")?.text;
        if (first)
          askToRead(el.getBoundingClientRect().top, () => {
            if (aloud) void voice.speak(first, false).catch(() => {});
          });
      },
      { threshold: 0.5 },
    );
    seen.observe(el);
    return () => seen.disconnect();
  });
  async function send() {
    const said = draft.trim();
    if (!said || thinking) return;
    draft = "";
    error = "";
    const before = talk;
    talk = [...talk, { who: "owner", text: said }];
    thinking = true;
    void tick().then(() => log?.scrollTo({ top: log.scrollHeight }));
    try {
      const r = await planner.ask(
        project,
        chatPrompt(context, questions, before, said, single),
        model,
        single ? "Inbox: talk" : "Before the run: talk",
        {
          agentId,
          lean: true,
          quiet: true,
        },
      );
      const reply = parseChatReply(r.text, questions);
      const next = applyReply(questions, reply);
      for (const v of reply.verdicts) {
        const q = next.find((x) => x.id === v.id);
        if (q) onverdict?.(q);
      }
      questions = next;
      say(
        reply.say ||
          (nextOpen(next)
            ? `Next: ${nextOpen(next)?.text}`
            : single
              ? "Thanks, the run goes on with that."
              : "I have everything I need."),
      );
    } catch (e) {
      error = `It could not answer (${errorText(e)}). Say it again, or answer under the question.`;
    } finally {
      thinking = false;
      void tick().then(() => box?.focus());
    }
  }

  function keydown(e: KeyboardEvent) {
    if (e.key === "Enter" && !e.shiftKey && !e.isComposing) {
      e.preventDefault();
      void send();
    }
  }

  // The microphone: what is heard is added to the chat box (the same helper as the agent chat's microphone).
  $effect(() => {
    void voice.follow();
    return voice.onEvent((e) => {
      if (e.ev === "listening") listening = String(e.why ?? "") === `dictate:${name}`;
      else if (e.ev === "heard" && listening) {
        listening = false;
        const text = String(e.text ?? "").trim();
        if (text) draft = draft.trim() ? `${draft.trimEnd()} ${text}` : text;
        void voice.stop().catch(() => {});
        void tick().then(() => box?.focus());
      } else if (e.ev === "nothing" || e.ev === "off") listening = false;
    });
  });

  /** Step 57: the system's own recognition first where the window has it, else the voice helper. */
  let systemDictation: Dictation | null = null;
  function mic() {
    if (listening) {
      listening = false;
      if (systemDictation) {
        systemDictation.stop();
        systemDictation = null;
      } else void voice.stop().catch(() => {});
      return;
    }
    const helper = () => void voice.dictate(`dictate:${name}`).catch((e) => (error = errorText(e)));
    if (listenerNow(platform.os) === "system") {
      listening = true;
      systemDictation = systemDictate(navigator.language || "en-US", {
        onText: (text) => {
          draft = withWords(draft, text);
          void tick().then(() => box?.focus());
        },
        onDone: () => {
          systemDictation = null;
          listening = false;
        },
        onFallback: () => {
          systemDictation = null;
          listening = false;
          helper();
        },
      });
      if (systemDictation) return;
      listening = false;
    }
    helper();
  }

  function toggleAloud() {
    const on = !aloud;
    clicked = on;
    muted = !on;
    if (on) {
      const last = [...talk].reverse().find((l) => l.who === "jagnar");
      if (last) void voice.speak(last.text, false).catch(() => {});
    } else void voice.stop().catch(() => {});
  }

  /** Under a question: take Jagnar's suggestion without typing. */
  function useSuggestion(q: AskQuestion) {
    if (!q.suggestion) return;
    questions = questions.map((x) => (x.id === q.id ? { ...x, verdict: q.suggestion, settledBefore: false } : x));
    const done = questions.find((x) => x.id === q.id);
    if (done) onverdict?.(done);
    const n = nextOpen(questions);
    say(n ? `Noted. Next: ${n.text}` : "I have everything I need. Start the run when you are ready.");
  }
</script>

<div class="ask" class:single>
  {#if !single}
    <ol class="list">
      {#each shown as q (q.id)}
        <li class:done={!!q.verdict}>
          <span class="q">{q.text}</span>
          {#if q.verdict}
            <span class="verdict"><Check size={12} /> {q.verdict}</span>
          {:else if q.suggestion}
            <span class="suggest"
              >I suggest: {q.suggestion}
              <button type="button" class="link" onclick={() => useSuggestion(q)}>Use this</button></span
            >
          {/if}
        </li>
      {/each}
      {#if settledBefore.length}
        <li class="settled">
          <button type="button" class="link" onclick={() => (showSettled = !showSettled)}
            >{showSettled ? "Hide" : "Show"} what I settled myself ({settledBefore.length})</button
          >
          {#if showSettled}
            <ul>
              {#each settledBefore as q (q.id)}
                <li><span class="q">{q.text}</span> <span class="verdict"><Check size={12} /> {q.verdict}</span></li>
              {/each}
            </ul>
            <span class="dim">To change one, say so in the chat.</span>
          {/if}
        </li>
      {/if}
    </ol>
  {/if}
  <div class="chat">
    <div class="head">
      <span>{open.length ? `${open.length} open` : "All answered"}</span>
      <button
        type="button"
        class="icon"
        class:on={aloud}
        title={aloud ? "Stop reading out loud" : "Read the questions out loud"}
        aria-label={aloud ? "Stop reading out loud" : "Read the questions out loud"}
        onclick={toggleAloud}
        >{#if aloud}<Volume2 size={14} />{:else}<VolumeX size={14} />{/if}</button
      >
    </div>
    <div class="log" bind:this={log}>
      {#each talk as l, i (i)}
        <p class={l.who}>{l.text}</p>
      {/each}
      {#if thinking}<p class="jagnar dim"><LoaderCircle size={12} class="spin" /> Thinking…</p>{/if}
    </div>
    {#if error}<p class="error">{error}</p>{/if}
    <div class="input">
      <textarea
        bind:this={box}
        bind:value={draft}
        rows="2"
        placeholder="Answer in your own words…"
        aria-label="Your answer"
        onkeydown={keydown}
        title="Enter sends, Shift+Enter starts a new line"></textarea>
      <div class="buttons">
        <button
          type="button"
          class="icon"
          class:on={listening}
          title={listening ? "Listening… (click to stop)" : "Answer by voice"}
          aria-label="Answer by voice"
          onclick={mic}><Mic size={14} /></button
        >
        <button
          type="button"
          class="icon"
          disabled={!draft.trim() || thinking}
          title="Send"
          aria-label="Send"
          onclick={() => void send()}><SendHorizontal size={14} /></button
        >
      </div>
    </div>
  </div>
</div>

<style>
  .ask {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(260px, 1fr));
    gap: var(--qx-space-3, 12px);
    align-items: start;
    margin: 6px 0;
  }

  .ask.single {
    grid-template-columns: minmax(0, 1fr);
  }

  .list {
    margin: 0;
    padding-left: 20px;
    color: var(--qx-text);
  }

  .list > li {
    margin: 0 0 8px;
  }

  .list li.done .q {
    color: var(--qx-text-secondary);
  }

  .q {
    display: block;
  }

  .verdict {
    display: inline-flex;
    gap: 4px;
    align-items: baseline;
    margin-top: 2px;
    color: var(--qx-success, #3fb950);
  }

  .suggest,
  .dim {
    display: block;
    margin-top: 2px;
    color: var(--qx-text-secondary);
  }

  .settled {
    list-style: none;
    margin-left: -20px;
  }

  .settled ul {
    margin: 4px 0;
    padding-left: 20px;
  }

  .chat {
    display: flex;
    flex-direction: column;
    border: 1px solid var(--qx-border);
    border-radius: 8px;
    background: var(--qx-bg-panel);
    min-height: 220px;
    max-height: 420px;
  }

  .head {
    display: flex;
    justify-content: space-between;
    align-items: center;
    padding: 4px 8px;
    border-bottom: 1px solid var(--qx-border);
    color: var(--qx-text-secondary);
    font-size: 0.92em;
  }

  .log {
    flex: 1;
    overflow-y: auto;
    padding: 6px 8px;
  }

  .log p {
    margin: 0 0 6px;
    padding: 4px 8px;
    border-radius: 8px;
    white-space: pre-wrap;
  }

  .log p.owner {
    margin-left: 24px;
    background: var(--qx-bg-hover, rgba(127, 127, 127, 0.15));
  }

  .log p.jagnar {
    margin-right: 12px;
  }

  .input {
    display: flex;
    gap: 4px;
    padding: 6px;
    border-top: 1px solid var(--qx-border);
  }

  .input textarea {
    flex: 1;
    resize: none;
    padding: 4px 6px;
    border: 1px solid var(--qx-border);
    border-radius: 6px;
    background: var(--qx-bg);
    color: var(--qx-text);
    font: inherit;
  }

  .buttons {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .icon {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 26px;
    height: 24px;
    padding: 0;
    border: 1px solid var(--qx-border);
    border-radius: 6px;
    background: transparent;
    color: var(--qx-text-secondary);
    cursor: pointer;
  }

  .icon.on {
    color: var(--qx-accent, #4c8dff);
    border-color: var(--qx-accent, #4c8dff);
  }

  .icon:disabled {
    opacity: 0.5;
    cursor: default;
  }

  .error {
    margin: 0 8px 4px;
    color: var(--qx-danger, #f85149);
  }

  .link {
    padding: 0;
    border: 0;
    background: none;
    color: var(--qx-accent, #4c8dff);
    cursor: pointer;
    font: inherit;
  }

  :global(.spin) {
    animation: spin 1s linear infinite;
  }

  @keyframes spin {
    to {
      transform: rotate(360deg);
    }
  }
</style>
