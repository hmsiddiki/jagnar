<script lang="ts">
  /**
   * Stage K (docs/PLAN-TASKS.md): the skills the owner taught Jagnar, on the Tasks page. A skill is a workflow in plain
   * words that the voice may use whenever asked (it lives in the account memory, so it follows the owner to their other
   * machines). "Watch me" starts a lesson on the shown machine: Jagnar notes what the owner does, then writes the steps
   * as a suggested skill to read, correct and approve. What a skill may do without asking is earned: only after a run
   * the owner marked as proven. Payments are never done by Jagnar. Saved sign-ins are typed by Jagnar itself into the
   * right site; the window never gets a password back.
   */
  import Plus from "@lucide/svelte/icons/plus";
  import GraduationCap from "@lucide/svelte/icons/graduation-cap";
  import { callOn, shownMachine, shownPlace } from "$lib/remote";
  import { settings } from "$lib/stores/settings.svelte";
  import { voice } from "$lib/stores/voice.svelte";
  import { ask } from "$lib/stores/confirm.svelte";
  import { errorText } from "$lib/api";

  type Skill = {
    id: string;
    name: string;
    steps: string;
    allow: string[];
    runs: number;
    proven: number;
    status: "active" | "suggested";
    source: "user" | "agent";
  };
  type Login = { site: string; user: string };
  type Card = { id: string; label: string; end: string; expiry: string };

  let { onnames }: { onnames?: (names: string[]) => void } = $props();

  const EARNABLE: [string, string][] = [
    ["send", "send"],
    ["post", "post"],
    ["add", "add"],
    ["delete", "delete"],
    ["submit", "submit forms"],
    ["close", "close windows"],
    ["sign_up", "sign up"],
  ];

  const place = $derived((void settings.machine, shownPlace()));
  let skills = $state<Skill[]>([]);
  let logins = $state<Login[]>([]);
  let cards = $state<Card[]>([]);
  let card = $state({ label: "", holder: "", number: "", expiry: "", cvc: "" });
  let code = $state("");
  let open = $state<string | null>(null);
  let draft = $state<{ id: string; name: string; steps: string } | null>(null);
  let error = $state("");
  let note = $state("");
  let busy = $state(false);
  let lesson = $state<{ id: string; secs: number; lines: number; problem?: string; last?: string[] } | null>(null);
  let lessonName = $state("");
  let login = $state({ site: "", user: "", password: "" });

  function call<T>(cmd: string, args: Record<string, unknown> = {}): Promise<T> {
    return callOn<T>(shownMachine(), cmd, args);
  }

  async function load(): Promise<void> {
    const asked = shownMachine();
    try {
      const [s, l, w, k] = await Promise.all([
        call<Skill[]>("skills_list", { suggested: true }),
        call<Login[]>("skills_logins").catch(() => []),
        call<typeof lesson>("skills_watch_status").catch(() => null),
        call<Card[]>("skills_cards").catch(() => []),
      ]);
      if (shownMachine() !== asked) return;
      skills = s;
      logins = l;
      cards = k;
      lesson = w;
      error = "";
      onnames?.(s.filter((x) => x.status === "active").map((x) => x.name));
    } catch (e) {
      if (shownMachine() !== asked) return;
      skills = [];
      error = errorText(e);
    }
  }

  $effect(() => {
    void settings.machine;
    void load();
  });

  // A lesson going on is followed every 2 seconds (its notes count); a written skill shows up when it arrives.
  $effect(() => {
    if (!lesson) return;
    const t = setInterval(() => {
      void call<typeof lesson>("skills_watch_status")
        .then((w) => {
          // Ended elsewhere (the voice's "I'm done"): its skill is being written; look for it.
          if (!w && lesson && !writing) writing = { known: skills.map((x) => x.id), tries: 0 };
          lesson = w;
        })
        .catch(() => {});
    }, 2000);
    return () => clearInterval(t);
  });

  async function act(fn: () => Promise<unknown>, done = ""): Promise<void> {
    busy = true;
    error = "";
    try {
      await fn();
      note = done;
      await load();
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = false;
    }
  }

  function saveDraft(): Promise<void> {
    const d = draft;
    if (!d) return Promise.resolve();
    return act(async () => {
      await call("skills_save", { id: d.id, name: d.name, steps: d.steps });
      draft = null;
    }, "Saved.");
  }

  function toggleAllow(s: Skill, what: string, on: boolean): Promise<void> {
    const allow = on ? [...s.allow, what] : s.allow.filter((a) => a !== what);
    return act(() => call("skills_allow", { id: s.id, allow }));
  }

  async function remove(s: Skill): Promise<void> {
    const yes = await ask(`Delete the skill "${s.name}"? It goes from all your machines at the next memory sync.`, {
      title: "Delete skill",
      kind: "warning",
      okLabel: "Delete",
    });
    if (yes) await act(() => call("skills_remove", { id: s.id }), "Deleted.");
  }

  function practise(s: Skill): Promise<void> {
    return act(async () => {
      const st = await call<Job>("skills_practice", { id: s.id, language: voice.languageName() });
      practice = { ...st, name: s.name };
    }, `Practising "${s.name}" on ${place}: hands off the mouse; moving it stops the job. When it is done, check what it did and press "That run went right" if it did.`);
  }

  // A practice run is followed every 2 seconds: its step, its question (answered here), then how it ended. Without
  // this the panel kept "Practising" and the old run count, so "That run went right" never showed.
  type Job = { id: string; state?: string; steps?: number; asking?: string; say?: string; code?: boolean };
  let practice = $state<(Job & { name: string }) | null>(null);
  $effect(() => {
    const p = practice;
    if (!p) return;
    const t = setInterval(() => {
      void call<Job | null>("voice_do_status")
        .then(async (st) => {
          if (practice?.id !== p.id) return;
          if (st?.id === p.id) {
            practice = { ...st, name: p.name };
            return;
          }
          const end = await call<Job | null>("voice_do_last").catch(() => null);
          if (practice?.id !== p.id) return;
          practice = null;
          note =
            end?.id === p.id
              ? `"${p.name}" ${end.state === "done" ? "is done" : end.state === "stopped" ? "was stopped" : "did not finish"}: ${end.say || "(it said nothing)"}${end.state === "done" ? ' If it went right, press "That run went right".' : ""}`
              : `"${p.name}" ended.`;
          await load();
        })
        .catch(() => {});
    }, 2000);
    return () => clearInterval(t);
  });

  function answerPractice(yes: boolean): Promise<void> {
    return act(() => call("voice_do_answer", { yes }));
  }

  /** Voice hands step 6: a one-time code typed here goes straight to the job (no model sees it). */
  function givePracticeCode(): Promise<void> {
    const text = code;
    return act(async () => {
      await call("voice_do_code", { text });
      code = "";
    });
  }

  function startLesson(): Promise<void> {
    return act(async () => {
      lesson = await call("skills_watch_start");
    }, `Watching ${place}: do the job the way you always do. Talk Jagnar through it if you like ("Hey Jagnar, …"). Then press Done.`);
  }

  // After Done the steps are written on the machine (seconds to a minute or two); the panel looks for the new
  // suggestion every 2.5 seconds for up to 3 minutes and opens it. Without this it only showed after a reload.
  let writing = $state<{ known: string[]; tries: number } | null>(null);
  $effect(() => {
    const w = writing;
    if (!w) return;
    const t = setInterval(() => {
      void call<Skill[]>("skills_list", { suggested: true })
        .then((all) => {
          if (writing !== w) return;
          const fresh = all.find((x) => x.status === "suggested" && !w.known.includes(x.id));
          if (fresh || ++w.tries > 72) {
            writing = null;
            skills = all;
            if (fresh) {
              open = fresh.id;
              note = `Jagnar wrote "${fresh.name}": read the steps, correct them if needed, then press Approve.`;
            }
          }
        })
        .catch(() => {});
    }, 2500);
    return () => clearInterval(t);
  });

  function endLesson(): Promise<void> {
    return act(async () => {
      const known = skills.map((x) => x.id);
      await call("skills_watch_stop", { name: lessonName.trim(), language: voice.languageName() });
      writing = { known, tries: 0 };
      lesson = null;
      lessonName = "";
    }, "Jagnar is writing the steps; the skill arrives here as a suggestion, and in the Inbox.");
  }

  function saveCard(): Promise<void> {
    const c = { ...card };
    return act(async () => {
      await call("skills_card_set", c);
      card = { label: "", holder: "", number: "", expiry: "", cvc: "" };
    }, "Card saved in this machine's credential store.");
  }

  function saveLogin(): Promise<void> {
    const l = { ...login };
    return act(async () => {
      await call("skills_login_set", l);
      login = { site: "", user: "", password: "" };
    }, "Sign-in saved in this machine's credential store.");
  }
</script>

<section class="skills">
  <h3><GraduationCap size={15} /> Skills</h3>
  <p class="muted">
    Jobs you taught Jagnar. The voice uses a skill when you ask for that job ("Hey Jagnar, do the weekly order"), and a
    screen task can follow one. Skills belong to your account memory, so they follow you to your other machines. What a
    skill may do without asking (send, delete…) is earned: only after a run you marked as gone right. Payments are
    always left to you.
  </p>

  <div class="bar">
    {#if lesson}
      <span class="live"
        >Watching {place}: {Math.floor(lesson.secs / 60)}:{String(lesson.secs % 60).padStart(2, "0")}, {lesson.lines}
        things noted</span
      >
      <input bind:value={lessonName} placeholder="Name for the job (optional)" aria-label="Name for the job" />
      <button type="button" class="btn primary" disabled={busy} onclick={() => void endLesson()}>Done</button>
      <button
        type="button"
        class="btn"
        disabled={busy}
        onclick={() =>
          void act(async () => {
            await call("skills_watch_cancel");
            lesson = null;
          }, "Lesson dropped; nothing was written.")}>Cancel</button
      >
      {#if lesson.problem}<span class="error small">{lesson.problem}</span>{/if}
      {#if lesson.last?.length}<span class="muted small">Last noted: {lesson.last[lesson.last.length - 1]}</span>{/if}
    {:else}
      <button type="button" class="btn primary" disabled={busy} onclick={() => void startLesson()}
        ><GraduationCap size={13} /> Watch me</button
      >
      <button type="button" class="btn" onclick={() => (draft = { id: "", name: "", steps: "" })}
        ><Plus size={13} /> Write one</button
      >
    {/if}
  </div>
  {#if practice}
    <div class="bar">
      <span class="live"
        >Practising "{practice.name}" on {place}{practice.steps ? `: step ${practice.steps}` : ""}. Hands off the mouse.</span
      >
      <button type="button" class="btn" disabled={busy} onclick={() => void act(() => call("voice_do_stop"))}
        >Stop</button
      >
    </div>
    {#if practice.asking && practice.code}
      <form
        class="bar"
        onsubmit={(e) => {
          e.preventDefault();
          void givePracticeCode();
        }}
      >
        <span>{practice.asking}</span>
        <input type="password" bind:value={code} autocomplete="one-time-code" placeholder="Code" aria-label="Code" />
        <button type="submit" class="btn primary" disabled={busy || !code.trim()}>Type it</button>
        <button type="button" class="btn" disabled={busy} onclick={() => void answerPractice(false)}>No code</button>
      </form>
    {:else if practice.asking}
      <div class="bar">
        <span>{practice.asking}</span>
        <button type="button" class="btn primary" disabled={busy} onclick={() => void answerPractice(true)}>Yes</button>
        <button type="button" class="btn" disabled={busy} onclick={() => void answerPractice(false)}>No</button>
      </div>
    {/if}
  {:else if note}<p class="muted small">{note}</p>{/if}
  {#if error}<p class="error">{error}</p>{/if}

  {#if draft && !draft.id}
    <form
      class="edit"
      onsubmit={(e) => {
        e.preventDefault();
        void saveDraft();
      }}
    >
      <input bind:value={draft.name} placeholder="Name (for example: Weekly order)" maxlength="80" />
      <textarea
        bind:value={draft.steps}
        rows="6"
        maxlength="3600"
        placeholder={"The steps in your words, one per line:\n1. Open the shop's site in Vivaldi.\n2. …"}></textarea>
      <div class="bar">
        <button type="submit" class="btn primary" disabled={busy}>Save</button>
        <button type="button" class="btn" onclick={() => (draft = null)}>Cancel</button>
      </div>
    </form>
  {/if}

  {#each skills as s (s.id)}
    <div class="entry" class:suggested={s.status === "suggested"}>
      <div class="head">
        <button type="button" class="link name" onclick={() => (open = open === s.id ? null : s.id)}>{s.name}</button>
        {#if s.status === "suggested"}<span class="badge">written by Jagnar: read and approve</span>{/if}
        <span class="muted small">runs {s.runs}, gone right {s.proven}</span>
        {#if s.allow.length}<span class="muted small">· without asking: {s.allow.join(", ")}</span>{/if}
      </div>
      {#if open === s.id}
        {#if draft?.id === s.id}
          <form
            class="edit"
            onsubmit={(e) => {
              e.preventDefault();
              void saveDraft();
            }}
          >
            <input bind:value={draft.name} maxlength="80" aria-label="Name" />
            <textarea bind:value={draft.steps} rows="8" maxlength="3600" aria-label="Steps"></textarea>
            <div class="bar">
              <button type="submit" class="btn primary" disabled={busy}
                >{s.status === "suggested" ? "Save and approve" : "Save"}</button
              >
              <button type="button" class="btn" onclick={() => (draft = null)}>Cancel</button>
            </div>
          </form>
        {:else}
          <pre class="steps">{s.steps}</pre>
          <div class="bar">
            {#if s.status === "suggested"}
              <button
                type="button"
                class="btn primary"
                disabled={busy}
                onclick={() =>
                  void act(() => call("skills_approve", { id: s.id }), "Approved: the voice can use it now.")}
                >Approve</button
              >
            {:else}
              <button type="button" class="btn primary" disabled={busy} onclick={() => void practise(s)}
                >Practise</button
              >
              {#if s.runs > s.proven}
                <button
                  type="button"
                  class="btn"
                  disabled={busy}
                  onclick={() => void act(() => call("skills_proven", { id: s.id }), "Marked as gone right.")}
                  >That run went right</button
                >
              {/if}
            {/if}
            <button type="button" class="btn" onclick={() => (draft = { id: s.id, name: s.name, steps: s.steps })}
              >Correct</button
            >
            <span class="spacer"></span>
            <button type="button" class="btn" disabled={busy} onclick={() => void remove(s)}>Delete</button>
          </div>
          {#if s.status === "active"}
            <div class="allow">
              <span class="muted small"
                >{s.proven ? "May do without asking:" : "After a run that went right, it can earn the right to:"}</span
              >
              {#each EARNABLE as [id, label] (id)}
                <label class="check small"
                  ><input
                    type="checkbox"
                    checked={s.allow.includes(id)}
                    disabled={busy || !s.proven}
                    onchange={(e) => void toggleAllow(s, id, (e.currentTarget as HTMLInputElement).checked)}
                  />
                  {label}</label
                >
              {/each}
              <span class="muted small">Payments: never (always your own press).</span>
            </div>
          {/if}
        {/if}
      {/if}
    </div>
  {:else}
    <p class="muted small">No skills yet: press "Watch me" and do a job you repeat, or say "Hey Jagnar, watch me".</p>
  {/each}

  <h3>Saved sign-ins</h3>
  <p class="muted small">
    Kept in {place}'s credential store. When a job needs to sign in, Jagnar types these itself, only into that site's
    page (it reads the browser's address bar first) and a password only into a password field. No model ever sees them.
  </p>
  {#each logins as l (l.site)}
    <div class="login">
      <span class="mono">{l.site}</span>
      <span class="muted">{l.user || "(no user name)"}</span>
      <span class="spacer"></span>
      <button
        type="button"
        class="btn"
        disabled={busy}
        onclick={() => void act(() => call("skills_login_remove", { site: l.site }), "Removed.")}>Remove</button
      >
    </div>
  {/each}
  <form
    class="bar"
    onsubmit={(e) => {
      e.preventDefault();
      void saveLogin();
    }}
  >
    <input bind:value={login.site} placeholder="Site (example.com)" spellcheck="false" aria-label="Site" />
    <input bind:value={login.user} placeholder="User name or email" spellcheck="false" aria-label="User name" />
    <input
      type="password"
      bind:value={login.password}
      autocomplete="new-password"
      placeholder="Password"
      aria-label="Password"
    />
    <button type="submit" class="btn" disabled={busy || !login.site.trim()}>Save sign-in</button>
  </form>

  <h3>Saved cards</h3>
  <p class="muted small">
    Kept in {place}'s credential store like the passwords. A job types a card's number, expiry or security code itself,
    only into a web page whose address the browser shows, after you say yes for that site. A model only sees "card
    ending 4417". Paying still needs your two yeses.
  </p>
  {#each cards as c (c.id)}
    <div class="login">
      <span class="mono">•••• {c.end}</span>
      <span class="muted">{c.label || "(no name)"}{c.expiry ? ` · expires ${c.expiry}` : ""}</span>
      <span class="spacer"></span>
      <button
        type="button"
        class="btn"
        disabled={busy}
        onclick={() => void act(() => call("skills_card_remove", { id: c.id }), "Removed.")}>Remove</button
      >
    </div>
  {/each}
  <form
    class="bar"
    onsubmit={(e) => {
      e.preventDefault();
      void saveCard();
    }}
  >
    <input bind:value={card.label} placeholder="Name (Visa)" spellcheck="false" aria-label="Card name" />
    <input bind:value={card.holder} placeholder="Name on card" spellcheck="false" aria-label="Name on card" />
    <input
      type="password"
      bind:value={card.number}
      autocomplete="off"
      inputmode="numeric"
      placeholder="Card number"
      aria-label="Card number"
    />
    <input bind:value={card.expiry} placeholder="MM/YY" spellcheck="false" aria-label="Expiry" />
    <input
      type="password"
      bind:value={card.cvc}
      autocomplete="off"
      inputmode="numeric"
      placeholder="Security code"
      aria-label="Security code"
    />
    <button type="submit" class="btn" disabled={busy || !card.number.trim()}>Save card</button>
  </form>
</section>

<style>
  .skills {
    margin-top: var(--qx-space-4, 20px);
  }

  h3 {
    display: flex;
    align-items: center;
    gap: 8px;
    margin: var(--qx-space-3) 0 var(--qx-space-2);
    font-size: 13px;
  }

  .muted {
    margin: 4px 0;
    color: var(--qx-text-secondary);
  }

  .small {
    font-size: var(--qx-text-small);
  }

  .error {
    color: var(--qx-status-failed);
  }

  .bar,
  .head,
  .allow,
  .login {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px;
    margin: var(--qx-space-2) 0;
  }

  .head {
    margin: 0;
  }

  .spacer {
    flex: 1;
  }

  .live {
    color: var(--qx-status-running, var(--qx-accent));
    font-weight: 600;
  }

  input:not([type="checkbox"]),
  textarea {
    min-width: 0;
    padding: 4px 8px;
    border: 1px solid var(--qx-border);
    border-radius: var(--qx-radius-button);
    background: var(--qx-bg-window);
    color: var(--qx-text);
    font: inherit;
    user-select: text;
  }

  input:focus,
  textarea:focus {
    outline: none;
    border-color: var(--qx-accent);
  }

  textarea {
    resize: vertical;
  }

  .mono {
    font-family: var(--qx-font-mono, monospace);
  }

  .edit {
    display: grid;
    gap: 6px;
    margin-bottom: var(--qx-space-3);
    padding: var(--qx-space-2) var(--qx-space-3);
    border: 1px solid var(--qx-accent);
    border-radius: var(--qx-radius-card);
  }

  .btn {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    height: 26px;
    padding: 0 9px;
    border: 1px solid var(--qx-border);
    border-radius: var(--qx-radius-button);
    background: var(--qx-bg-panel);
    color: var(--qx-text);
    font: inherit;
    cursor: pointer;
  }

  .btn:disabled {
    opacity: 0.6;
    cursor: default;
  }

  .btn.primary {
    background: var(--qx-accent);
    border-color: var(--qx-accent);
    color: #fff;
  }

  .link {
    padding: 0;
    border: 0;
    background: none;
    color: var(--qx-accent);
    font: inherit;
    cursor: pointer;
  }

  .name {
    font-weight: 600;
  }

  .entry {
    padding: 6px var(--qx-space-2);
    border-bottom: 1px solid var(--qx-border);
  }

  .entry.suggested {
    border-left: 3px solid var(--qx-status-waiting);
  }

  .badge {
    padding: 0 6px;
    border-radius: 8px;
    background: color-mix(in srgb, var(--qx-status-waiting) 20%, transparent);
    font-size: var(--qx-text-small);
  }

  .steps {
    margin: 6px 0;
    white-space: pre-wrap;
    font: inherit;
    user-select: text;
  }

  .check {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    color: var(--qx-text-secondary);
  }

  .login {
    margin: 2px 0;
  }
</style>
