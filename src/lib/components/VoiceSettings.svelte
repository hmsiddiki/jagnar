<script lang="ts">
  /**
   * Settings → Voice (O4 V-A): This PC's voice assistant. Say "Hey Jagnar" (or click the mic in a chat), talk, and it
   * answers out loud. Hearing runs on this computer unless online hearing (the user's own key) is chosen; waiting for the
   * wake word always does. Turning it on fetches the
   * voice once (the helper and its models, about 340 MB).
   */
  import { settings } from "$lib/stores/settings.svelte";
  import { onMount } from "svelte";
  import VoiceCheck from "./VoiceCheck.svelte";
  import VoiceKnows from "./VoiceKnows.svelte";
  import { brain } from "$lib/stores/brain.svelte";
  import { guides } from "$lib/stores/guides.svelte";
  import {
    voice,
    spellingOf,
    namesOf,
    VOICE_NAMES,
    SPEAK_LANGS,
    LISTEN_LANGS,
    listenerSuggestion,
    localNemotronOffered,
    talkerOf,
    judgeOf,
    judgeStrong,
    talkerSetUp,
    JUDGE_PICKS,
    textReader,
    workSettings,
    NEMOTRON_FREE,
    NEMOTRON_LOCAL,
    CLOUDFLARE_TALK,
    GEMINI_TALK,
    REVIEW_OFF,
    type VoiceSettings,
    type VoiceThinkers,
    type VoiceKey,
    webKeptLine,
    type WebKept,
    type Talker,
  } from "$lib/stores/voice.svelte";
  import { TALKER_NAMES } from "$lib/voiceFallback";
  import { PROJECT_MODEL_PICKS, projectModelsOf } from "$lib/voiceStudy";
  import { gradeOf, gradeWords, strengthRelease } from "$lib/voiceStrength";
  import { paidAgent } from "$lib/agents/providers";
  import { automaticWords, paidModelChoices, reviewOffWarning } from "$lib/agents/paidVoice";
  import { PERSONALITIES, type Personality } from "$lib/voiceMood";
  /** Gemini Live voices for live mode. */
  const LIVE_VOICES = ["Kore", "Puck", "Charon", "Fenrir", "Aoede", "Leda", "Orus", "Zephyr"];

  // Teach it my voice: the user says "Hey Jagnar" five times (close, and from where they sit); how the listener writes
  // each one is kept, so their own way of saying the name wakes it.
  const TIMES = 5;
  // Online hearing (Settings, Voice, Hearing your words): which keys This PC has, and the one being typed.
  let keyHave = $state<Record<string, boolean>>({});
  let keyText = $state("");
  /** S6: the web search key being typed (its own box, so it never goes to a listener). */
  let searchKeyText = $state("");
  /** The voice's log: "ask" while Clear waits for a second click, "done" once cleared. */
  let logClear = $state<"" | "ask" | "done">("");

  async function clearLog() {
    if (logClear !== "ask") {
      logClear = "ask";
      return;
    }
    await voice.clearLog();
    logClear = "done";
  }
  async function loadKeys() {
    const [groq, deepgram, brave, tavily] = await Promise.all(
      (["groq", "deepgram", "brave", "tavily"] as const).map((p) => voice.hasKey(p)),
    );
    keyHave = { groq, deepgram, brave, tavily };
  }
  async function saveKey(p: VoiceKey, text = keyText) {
    try {
      await voice.setKey(p, text.trim());
      if (text === keyText) keyText = "";
      await loadKeys();
    } catch (e) {
      voice.error = String(e);
    }
  }
  // Who thinks for the voice (owner 2026-12-02): what This PC has, and what Jagnar suggests (never forced).
  let thinkers = $state<VoiceThinkers | null>(null);
  onMount(() => {
    void loadKeys();
    void voice
      .webKept()
      .then((k) => (webKept = k))
      .catch(() => {});
    void voice
      .thinkers()
      .then((t) => (thinkers = t))
      .catch(() => {});
  });
  /** The setting as one choice: "", "claude", "free" or "local:<model>". */
  function thinkerOf(v: VoiceSettings): string {
    return v.thinker === "local" && v.thinker_model
      ? `local:${v.thinker_model}`
      : v.thinker === "local"
        ? ""
        : (v.thinker ?? "");
  }
  function setThinker(choice: string) {
    const done = choice.startsWith("local:")
      ? set({ thinker: "local", thinker_model: choice.slice(6) })
      : set({ thinker: choice as VoiceSettings["thinker"], thinker_model: "" });
    // PLAN-VOICE-HANDS 20: a model the strength table does not know gets its short check when it is picked.
    void Promise.resolve(done).then(() => {
      const v = voice.status?.settings;
      if (!v?.thinker || !talkHave) return;
      const t = talkerOf(v, talkHave);
      if (voice.gradeFor(t).grade === "unknown") void voice.checkStrength(t).catch(() => {});
    });
  }
  /** PLAN-SEARCH 4: what is kept of the web, and what went wrong when clearing it. */
  let webKept = $state<WebKept | null>(null);
  let webNote = $state("");
  async function forgetWeb() {
    webNote = "";
    try {
      webKept = await voice.forgetWeb();
    } catch (e) {
      webNote = `Not cleared: ${e}`;
    }
  }
  // PLAN-VOICE-HANDS 7: who talks and who works.
  /** The NVIDIA key being typed (Nemotron free), and what saving it said. */
  let nvidiaKeyText = $state("");
  let nvidiaNote = $state("");
  async function saveNvidiaKey() {
    const err = await brain.setKey("nvidia", nvidiaKeyText.trim());
    if (!err) voice.keySaved();
    nvidiaNote = err || "Kept in this computer's credential store.";
    nvidiaKeyText = "";
    thinkers = await voice.thinkers().catch(() => thinkers);
  }
  /** Settings, Voice, "Try Nemotron": the last try's result. */
  let nemotronTry = $state<{ state: "trying" | "ok" | "failed"; text: string } | null>(null);
  async function tryNemotron() {
    nemotronTry = { state: "trying", text: "Asking Nemotron…" };
    const r = await voice.tryNemotron();
    nemotronTry = { state: r.ok ? "ok" : "failed", text: r.text };
  }
  /** Settings, Voice, "Try Cloudflare": the last try's result. */
  let cloudflareTry = $state<{ state: "trying" | "ok" | "failed"; text: string } | null>(null);
  async function tryCloudflare() {
    cloudflareTry = { state: "trying", text: "Asking Cloudflare…" };
    const r = await voice.tryCloudflare();
    cloudflareTry = { state: r.ok ? "ok" : "failed", text: r.text };
  }
  /** What This PC has, for Automatic. */
  let have = $derived(
    thinkers
      ? {
          nvidiaKey: thinkers.nvidiaKey,
          geminiKey: thinkers.geminiKey,
          claude: thinkers.claude,
          cloudflareUrl: thinkers.cloudflareUrl,
        }
      : null,
  );
  /** A model's name in words; `model` is the one on this computer when "local". */
  function talkerWords(t: Talker, model: string | undefined): string {
    return t === "local" ? `${model} on this computer` : t === "free" ? "the free models" : TALKER_NAMES[t];
  }
  /** Who talks now, in words (Automatic decided). */
  let talkingNow = $derived.by(() => (s && have ? talkerWords(talkerOf(s, have), s.thinker_model) : ""));
  /** PLAN-VOICE-HANDS 21: what judgeOf knows here, with whether free models are set up. */
  let talkHave = $derived(have ? { ...have, free: settings.value.brain.models.length > 0 } : null);
  const strong = (t: Talker) => voice.gradeFor(t).grade === "strong";
  /** Who talks now (a hand pick or Automatic decided). */
  let talker = $derived.by(() => (s && have ? talkerOf(s, have) : null));
  /** How strong a talker picked by hand is (Automatic always has a judge). */
  let graded = $derived.by(() => (s?.thinker && talker ? voice.gradeFor(talker) : null));
  /** The strong judges a light talker picked by hand may get here. */
  let judgePicks = $derived(
    talker && talkHave
      ? JUDGE_PICKS.filter((t) => t !== talker && talkerSetUp(t, talkHave!) && judgeStrong(t, strong))
      : [],
  );
  /** The judge Automatic gives a light talker picked by hand. */
  let autoJudge = $derived.by(() => (s && talkHave ? judgeOf({ ...s, judge: "" }, talkHave, strong) : null));
  /** Who decides now, in words (Automatic decided). */
  let decidingNow = $derived.by(() =>
    s && talkHave ? talkerWords(judgeOf(s, talkHave, strong), s.thinker_model) : "",
  );
  /** The short check's result in words. */
  function checkWords(id: string): string {
    const c = s?.strength_checks?.[id];
    return c ? `short check: ${c.score} of ${c.of} right on ${c.at}` : "";
  }
  let localNemotron = $derived(thinkers?.models.some((m) => m.name.startsWith("nemotron-mini")) ?? false);
  let fetching = $derived(guides.pulling[NEMOTRON_LOCAL]);
  /** Fetches Nemotron 4B into Ollama, then picks it. */
  async function fetchNemotron() {
    const ollama = settings.value.brain.providers.find((p) => p.id === "ollama");
    if (!ollama || !(await guides.pull(ollama, NEMOTRON_LOCAL))) return;
    thinkers = await voice.thinkers().catch(() => thinkers);
    setThinker(`local:${NEMOTRON_LOCAL}`);
  }
  /** V3: online models from Settings, Models (they must read pictures; the user knows which do). */
  // PLAN-ASSISTANT 1: what the automatic screen reader uses here, in order (NVIDIA never reads the screen).
  let autoReader = $derived(
    [
      textReader((thinkers?.models ?? []).map((m) => m.name)) &&
        `the list to ${textReader((thinkers?.models ?? []).map((m) => m.name))}`,
      "pictures to Gemini Flash-Lite (free, Google AI Studio key)",
      thinkers?.claude === false ? "" : "then Claude Code",
    ]
      .filter(Boolean)
      .join(", "),
  );
  let onlineModels = $derived(settings.value.brain.models.filter((m) => !m.local && !m.id.startsWith("ollama/")));
  let suggested = $derived(
    !thinkers ? "" : thinkers.suggest.kind === "local" ? `local:${thinkers.suggest.model}` : thinkers.suggest.kind,
  );

  let teaching = $state(false);
  // The voice check (docs/PLAN-VOICE-CHECK.md): open now; it opens by itself for a microphone + speaker never checked.
  let checking = $state(false);
  let watchBusy = $state(false);
  let watchDone = $state("");
  $effect(() => {
    if (voice.checkOffer && voice.status?.settings.on) checking = true;
  });

  async function turnDown(changeDb: number) {
    watchBusy = true;
    try {
      const r = await voice.micLevel({ changeDb });
      watchDone = r.ok
        ? `Microphone level: ${Math.round(Number(r.before_db))} dB → ${Math.round(Number(r.after_db))} dB.`
        : `The microphone level could not be changed: ${String(r.msg ?? "")}`;
      voice.watchNote = null;
    } catch (e) {
      watchDone = String(e instanceof Error ? e.message : e);
    } finally {
      watchBusy = false;
    }
  }
  let taught = $state<string[]>([]);
  let teachNote = $state("");
  let stopTeach: (() => void) | null = null;

  function teach() {
    teaching = true;
    taught = [];
    teachNote = `Say "Hey Jagnar" now (1 of ${TIMES}). Try once close, then from where you usually sit.`;
    stopTeach = voice.onEvent((e) => {
      if (!teaching) return;
      if (e.ev === "heard") {
        const said = String(e.text ?? "");
        taught = [...taught, said];
        if (taught.length >= TIMES) return endTeach();
        teachNote = `Heard "${said}". Say it again (${taught.length + 1} of ${TIMES}).`;
        setTimeout(() => void voice.listen("teach").catch(() => {}), 700);
      } else if (e.ev === "nothing") {
        teachNote = `Nothing heard. Say "Hey Jagnar" (${taught.length + 1} of ${TIMES}).`;
        setTimeout(() => void voice.listen("teach").catch(() => {}), 300);
      }
    });
    void voice.listen("teach").catch((e) => {
      teachNote = String(e);
      endTeach();
    });
  }

  function endTeach() {
    teaching = false;
    stopTeach?.();
    stopTeach = null;
    void voice.stop().catch(() => {});
    const kept = taught.map(spellingOf).filter((w): w is string => !!w);
    teachNote = kept.length
      ? `Ready to keep ${kept.length} way${kept.length === 1 ? "" : "s"} it heard you: ${[...new Set(kept)].join(", ")}.`
      : 'It did not hear a greeting and the name; try again, starting with "Hey".';
  }

  async function keepTaught() {
    const kept = taught.map(spellingOf).filter((w): w is string => !!w);
    const all = [...new Set([...(s?.wake_words ?? []), ...kept])].slice(-12);
    await set({ wake_words: all });
    taught = [];
    teachNote = 'Kept. Say "Hey Jagnar" from your chair to try it.';
  }

  let st = $derived(voice.status);
  let s = $derived(st?.settings);
  // PLAN-VOICE-HANDS 40: the Paid section (the paid agent's models, apart from the free talkers).
  let paid = $derived(paidAgent());
  let paidModels = $derived(paid ? [...paid.models, ...(paid.moreModels ?? [])] : []);
  const paidGrade = (id: string) => gradeOf(id, strengthRelease.rows, s?.strength_checks).grade;
  let paidChoices = $derived(paidModelChoices(paidModels, paidGrade));
  let paidRoles = $derived(paid?.voiceRoles);
  /** The paid model that talks now: the pick, else the agent's talker. */
  let paidTalker = $derived(s?.claude_talk_model?.trim() || paidRoles?.talker || "");
  let paidTalkerGrade = $derived(paidTalker ? paidGrade(paidTalker) : "unknown");
  let paidTalkerLabel = $derived(paidModels.find((m) => m.id === paidTalker)?.label ?? paidTalker);
  let reviewWarning = $derived(
    reviewOffWarning(s?.claude_review_model === REVIEW_OFF, paidTalkerLabel, paidTalkerGrade),
  );
  let busy = $state(false);

  onMount(() => {
    void voice.follow();
    void voice.refresh();
  });

  async function set(values: Partial<VoiceSettings>) {
    busy = true;
    await voice.set(values);
    busy = false;
  }

  const mb = (n: number) => Math.round(n / 1e6);
  let pct = $derived(
    voice.progress && voice.progress.total ? Math.round((voice.progress.done / voice.progress.total) * 100) : 0,
  );
  const STATE_WORDS: Record<string, string> = {
    off: "Off",
    setup: "Fetching the voice…",
    starting: "Starting…",
    idle: 'Ready: say "Hey Jagnar"',
    listening: "Listening…",
    waiting: "Thinking…",
    speaking: "Talking…",
    muted: "Muted",
  };
</script>

<h2>Voice</h2>
<p class="intro">
  Say <strong>"Hey Jagnar"</strong> (said "JAG-nar") and talk: it goes to the chat. Replies are read aloud when you ask for
  it. The microphone in the chat box types what you say into the box. The microphone works with the voice on or off. Hearing
  runs on this computer unless you choose online hearing below; waiting for "Hey Jagnar" always stays here.
</p>

{#if st?.available}
  <p class="intro warn">{st.available}</p>
{:else if st}
  <label class="auto">
    <input type="checkbox" checked={s?.on} disabled={busy} onchange={(e) => set({ on: e.currentTarget.checked })} />
    <span>
      <strong>Voice assistant</strong>
      <span class="muted">
        {#if !st.helper || !st.models}
          Turning it on fetches the voice once (about {st.downloadMb} MB) from jagnar.com.
        {:else}
          {STATE_WORDS[voice.state] ?? voice.state}
        {/if}
      </span>
    </span>
  </label>

  {#if voice.state === "setup" || voice.progress}
    <div class="card">
      <div class="row">
        <span>Fetching the voice…</span>
        <span class="muted">{voice.progress ? `${mb(voice.progress.done)} of ${mb(voice.progress.total)} MB` : ""}</span
        >
      </div>
      <div class="bar"><div class="fill" style:width="{pct}%"></div></div>
    </div>
  {/if}

  {#if voice.error}<p class="intro warn" role="alert">{voice.error}</p>{/if}

  {#if voice.timing.length}
    {@const last = voice.timing[voice.timing.length - 1]}
    <p class="intro muted">
      Last answer: first words after {(last.firstWordsMs / 1000).toFixed(1)} s, finished thinking after {(
        last.totalMs / 1000
      ).toFixed(1)} s.
    </p>
  {/if}

  {#if s}
    {#if s.on}
      {#if checking}
        <VoiceCheck settings={s} onclose={() => (checking = false)} />
      {:else}
        <div class="card">
          <div class="row">
            <span>
              <strong>Check my voice setup</strong>
              <span class="muted">
                About a minute: it listens to your room, your voice and its own voice from your speakers, then sets
                itself up for this microphone and speaker.
              </span>
            </span>
            <button type="button" class="btn" disabled={!voice.ready} onclick={() => (checking = true)}>Check</button>
          </div>
        </div>
      {/if}
      {#if voice.watchNote}
        {@const note = voice.watchNote}
        <div class="card">
          <div class="row">
            <span>{note.say}</span>
            <span class="pair">
              {#if note.changeDb !== undefined}
                <button type="button" class="btn" disabled={watchBusy} onclick={() => turnDown(note.changeDb ?? -6)}
                  >Turn it down</button
                >
                <button type="button" class="btn" onclick={() => (voice.watchNote = null)}>Not now</button>
              {:else}
                <button type="button" class="btn" onclick={() => (voice.watchNote = null)}>OK</button>
              {/if}
            </span>
          </div>
        </div>
      {/if}
      {#if watchDone}<p class="intro muted">{watchDone}</p>{/if}
    {/if}
    <div class="card" class:off={!s.on}>
      <label class="row check">
        <span>
          <strong>Wake word "Hey Jagnar"</strong>
          <span class="muted">Off: it only listens when you click the microphone in a chat.</span>
        </span>
        <input type="checkbox" checked={s.wake} onchange={(e) => set({ wake: e.currentTarget.checked })} />
      </label>
      <div class="row">
        <span>
          <strong>Your own calling name</strong>
          <span class="muted">
            One more name it answers to, besides Jagnar ("Jarvis", anything). English letters; it listens for how it
            sounds.
          </span>
        </span>
        <input
          type="text"
          value={s.wake_name ?? ""}
          placeholder="None"
          maxlength="24"
          onchange={(e) => set({ wake_name: e.currentTarget.value.trim() })}
        />
      </div>
      <div class="row">
        <span>
          <strong>Teach it my voice</strong>
          <span class="muted">
            Say "Hey Jagnar" {TIMES} times, so your way of saying it wakes it from where you sit.
            {#if s.wake_words?.length}It knows {s.wake_words.length} of your ways now.{/if}
          </span>
        </span>
        <span class="pair">
          {#if teaching}
            <button type="button" class="btn" onclick={endTeach}>Stop</button>
          {:else}
            <button type="button" class="btn" disabled={!voice.ready} onclick={teach}>Teach</button>
            {#if s.wake_words?.length}
              <button type="button" class="btn" onclick={() => set({ wake_words: [] })}>Forget them</button>
            {/if}
          {/if}
        </span>
      </div>
      {#if teachNote}
        <div class="row">
          <span class="muted">{teachNote}</span>
          {#if !teaching && taught.some((t) => spellingOf(t))}
            <button type="button" class="btn" onclick={keepTaught}>Keep</button>
          {/if}
        </div>
      {/if}
      <label class="row check">
        <span>
          <strong>Read chat replies aloud</strong>
          <span class="muted">Or just say "Hey Jagnar, read the replies" or "stop reading the replies".</span>
        </span>
        <input
          type="checkbox"
          checked={s.read_replies}
          onchange={(e) => set({ read_replies: e.currentTarget.checked })}
        />
      </label>
      <label class="row check">
        <span>
          <strong>Read a run's questions aloud</strong>
          <span class="muted"
            >Only for the plan open on screen, and only the question in view; needs the voice assistant on. Off: a
            question is read only when you press its speaker button.</span
          >
        </span>
        <input
          type="checkbox"
          checked={!!settings.value.readRunQuestions}
          onchange={(e) => void settings.set("readRunQuestions", e.currentTarget.checked)}
        />
      </label>
      <label class="row check">
        <span>
          <strong>Read Inbox questions aloud</strong>
          <span class="muted"
            >When the Inbox is open, the question in view reads itself; needs the voice assistant on. Off: only its
            speaker button reads it.</span
          >
        </span>
        <input
          type="checkbox"
          checked={!!settings.value.readInboxQuestions}
          onchange={(e) => void settings.set("readInboxQuestions", e.currentTarget.checked)}
        />
      </label>
      <label class="row check">
        <span>
          <strong>Say reminders aloud</strong>
          <span class="muted"
            >When a reminder comes (from this computer or a connected machine), Jagnar says it once; needs the voice
            assistant on and a Jagnar window open. The banner and the Inbox item come either way.</span
          >
        </span>
        <input
          type="checkbox"
          checked={settings.value.readReminders !== false}
          onchange={(e) => void settings.set("readReminders", e.currentTarget.checked)}
        />
      </label>
      <div class="row">
        <span>
          <strong>Live mode voice</strong>
          <span class="muted"
            >Live mode (the Live button on the face, or say "watch my screen") works through Google Gemini Live with
            your free Google AI Studio key; it hears you and sees your screen only while it is on. Jagnar's own voice
            says its answers, as everywhere else; a Gemini voice answers a little sooner, in a different voice.</span
          >
        </span>
        <select
          value={settings.value.liveVoice ?? ""}
          onchange={(e) => void settings.set("liveVoice", e.currentTarget.value)}
        >
          <option value="">Jagnar's own voice</option>
          {#each LIVE_VOICES as v (v)}<option value={v}>Gemini voice: {v}</option>{/each}
        </select>
      </div>
      <label class="row">
        <span>
          <strong>Live mode model</strong>
          <span class="muted">Empty: Jagnar's default Gemini Live model.</span>
        </span>
        <input
          type="text"
          placeholder="gemini-4-live"
          value={settings.value.liveModel ?? ""}
          onchange={(e) => void settings.set("liveModel", e.currentTarget.value.trim())}
        />
      </label>
      <label class="row check">
        <span>
          <strong>Decide simple things on this computer</strong>
          <span class="muted"
            >"Stop", "go on", "open the Inbox", "what time is it": understood here in any language and done at once,
            without asking a model. Anything else goes to the model as before. Uses a small 135 MB model.</span
          >
        </span>
        <input
          type="checkbox"
          checked={s.decide_here !== false}
          onchange={(e) => set({ decide_here: e.currentTarget.checked })}
        />
      </label>
      <label class="row check">
        <span>
          <strong>Keep listening</strong>
          <span class="muted"
            >For a long conversation: no "Hey Jagnar" needed, and quiet (reading, coding) does not end it. It stays on
            until you say "stop listening" or click the assistant. Talk not meant for Jagnar is let go. Or just say "Hey
            Jagnar, keep listening".</span
          >
        </span>
        <input type="checkbox" checked={!!s.stay} onchange={(e) => set({ stay: e.currentTarget.checked })} />
      </label>
      <div class="row">
        <span>
          <strong>Voice talks with</strong>
          <span class="muted">
            The model you talk with: it answers plain talk; what to do is decided by the model below, real jobs go to
            the worker.
            {#if thinkers}Now: {talkingNow === decidingNow
                ? `${talkingNow}, talking and deciding`
                : `${talkingNow} talks, ${decidingNow} decides what to do`}.{/if}
            {#if suggested && thinkerOf(s) !== suggested}
              Suggested here: {thinkers?.suggest.why}
              <button type="button" class="link" onclick={() => setThinker(suggested)}>Use the suggestion</button>
            {/if}
          </span>
        </span>
        <select value={thinkerOf(s)} onchange={(e) => setThinker(e.currentTarget.value)}>
          <option value=""
            >Automatic (Cloudflare or Nemotron free talks; Gemini free, else the paid agent, decides every action)</option
          >
          <option value="nemotron"
            >Nemotron free (NVIDIA, your own key){thinkers && !thinkers.nvidiaKey ? " (key needed)" : ""}</option
          >
          <option value="cloudflare"
            >Cloudflare free (Workers AI, your own account){thinkers && !thinkers.cloudflareUrl
              ? " (account ID and token needed)"
              : ""}</option
          >
          <option value="gemini"
            >Gemini free (Google AI Studio, your own key){thinkers && !thinkers.geminiKey
              ? " (key needed)"
              : ""}</option
          >
          {#if localNemotron || localNemotronOffered(thinkers?.freeRamGb ?? 0, thinkers?.models ?? [])}
            <option value={`local:${NEMOTRON_LOCAL}`}
              >Nemotron 4B on this computer{localNemotron ? "" : " (fetched when chosen, about 3 GB)"}</option
            >
          {/if}
          {#each (thinkers?.models ?? []).filter((m) => m.name !== NEMOTRON_LOCAL) as m (m.name)}
            <option value={`local:${m.name}`}>On this computer: {m.name} ({m.gb} GB)</option>
          {/each}
          {#if s.thinker === "local" && s.thinker_model && s.thinker_model !== NEMOTRON_LOCAL && !thinkers?.models.some((m) => m.name === s.thinker_model)}
            <option value={`local:${s.thinker_model}`}>On this computer: {s.thinker_model} (not found in Ollama)</option
            >
          {/if}
          <option value="free">Another free model (OpenRouter free and the others in Settings, Models)</option>
          <option value="claude"
            >The paid agent: Claude Code, kept warm{thinkers && !thinkers.claude ? " (not installed here)" : ""}</option
          >
        </select>
      </div>
      {#if graded && talker}
        <p class="muted" aria-live="polite">
          How clever {talkingNow} is: {gradeWords(graded)}{graded.from === "table"
            ? " (from the benchmark table)"
            : graded.from === "check"
              ? ` (${checkWords(graded.id)})`
              : ""}.
          {#if graded.from !== "table" && graded.id}
            <button
              type="button"
              class="link"
              disabled={voice.checkingNow === graded.id}
              onclick={() => talker && voice.checkStrength(talker, true)}
              >{voice.checkingNow === graded.id
                ? "Checking..."
                : graded.from === "check"
                  ? "Check again"
                  : "Check now"}{talker === "claude" ? " (paid, a few cents)" : ""}</button
            >
          {/if}
        </p>
        {#if graded.grade !== "strong" && talker !== "claude"}
          <div class="row">
            <span>
              <strong>Decides with</strong>
              <span class="muted">
                {talkingNow} talks; this cleverer model checks and decides every action it would take.
              </span>
            </span>
            <select
              value={s.judge ?? ""}
              onchange={(e) => set({ judge: e.currentTarget.value as VoiceSettings["judge"] })}
            >
              <option value=""
                >Automatic{autoJudge && autoJudge !== talker
                  ? ` (${talkerWords(autoJudge, s.thinker_model)})`
                  : " (no stronger model set up here)"}</option
              >
              {#each judgePicks as j (j)}
                <option value={j}>{talkerWords(j, s.thinker_model)}</option>
              {/each}
              {#if s.judge && !judgePicks.includes(s.judge)}
                <option value={s.judge}>{talkerWords(s.judge, s.thinker_model)} (not set up or not strong here)</option>
              {/if}
            </select>
          </div>
        {/if}
      {/if}
      {#if s.thinker === "nemotron" || (!s.thinker && thinkers?.nvidiaKey && !thinkers?.cloudflareUrl)}
        <p class="muted">
          Nemotron free runs on NVIDIA's servers under its trial terms: NVIDIA keeps what is said to improve its models.
          When it stops answering, Jagnar falls back to the next model and says so once.
        </p>
        {#if thinkers?.nvidiaKey}
          <div class="row nemotron-try" aria-live="polite">
            <span class="muted">
              {nemotronTry ? nemotronTry.text : "Asks Nemotron one short question the way a voice turn does."}
            </span>
            <button
              type="button"
              class="btn"
              class:bad={nemotronTry?.state === "failed"}
              disabled={nemotronTry?.state === "trying"}
              onclick={() => void tryNemotron()}>Try Nemotron</button
            >
          </div>
        {/if}
      {/if}
      {#if s.thinker === "cloudflare" || (!s.thinker && thinkers?.cloudflareUrl)}
        <p class="muted">
          Cloudflare free runs on Cloudflare's servers: 10,000 neurons a day (about 200 voice turns, shared with
          pictures), reset at 00:00 UTC. When they are used up, Jagnar falls back to the next model and says so once.
        </p>
        {#if thinkers?.cloudflareUrl}
          <div class="row nemotron-try" aria-live="polite">
            <span class="muted">
              {cloudflareTry ? cloudflareTry.text : "Asks Cloudflare one short question the way a voice turn does."}
            </span>
            <button
              type="button"
              class="btn"
              class:bad={cloudflareTry?.state === "failed"}
              disabled={cloudflareTry?.state === "trying"}
              onclick={() => void tryCloudflare()}>Try Cloudflare</button
            >
          </div>
        {:else}
          <p class="muted">
            Add your Cloudflare account ID and a Workers AI token in Settings, Models, Cloudflare Workers AI (Step by
            step shows where to find both).
          </p>
        {/if}
      {/if}
      {#if s.thinker === "gemini" || (!s.thinker && !thinkers?.cloudflareUrl && thinkers?.geminiKey)}
        <p class="muted">
          Gemini free runs on Google's servers with your AI Studio key ({GEMINI_TALK.replace("models/", "")}), under its
          free-tier daily limit; on the free tier Google may use what is said to improve its models. When the limit is
          used up, Jagnar falls back to the next model and says so once.
          {#if thinkers && !thinkers.geminiKey}Add the key in Settings, Models, Google Gemini (AI Studio).{/if}
        </p>
      {/if}
      {#if s.thinker === "cloudflare"}
        <div class="row">
          <span>
            <strong>Cloudflare model</strong>
            <span class="muted">Empty: {CLOUDFLARE_TALK}. Any text model id from Workers AI works.</span>
          </span>
          <input
            value={s.cf_model ?? ""}
            placeholder={CLOUDFLARE_TALK}
            onchange={(e) => set({ cf_model: e.currentTarget.value.trim() })}
          />
        </div>
      {/if}
      {#if paid && (s.thinker === "claude" || thinkers?.claude)}
        <div class="paid" role="group" aria-label="Paid models">
          <p class="paid-head">
            <strong>Paid: {paid.name}</strong>
            <span class="muted"
              >Its own models, apart from the free talkers above; every one is paid per use. Used when the paid agent
              talks (Voice talks with). Jagnar never switches a pick by itself.</span
            >
          </p>
          <div class="row">
            <span>
              <strong>Talks with</strong>
              <span class="muted"
                >Answers, looks at the screen and clicks. Automatic: the agent's cheapest fast model.</span
              >
            </span>
            <select
              value={s.claude_talk_model ?? ""}
              onchange={(e) => set({ claude_talk_model: e.currentTarget.value })}
            >
              <option value="">{automaticWords(paidRoles?.talker ?? "", paidModels, paidGrade)}</option>
              {#each paidChoices as c (c.id)}
                <option value={c.id}>{c.label}</option>
              {/each}
              {#if s.claude_talk_model && !paidChoices.some((c) => c.id === s.claude_talk_model)}
                <option value={s.claude_talk_model}>{s.claude_talk_model} · paid (no longer offered)</option>
              {/if}
            </select>
          </div>
          <div class="row">
            <span>
              <strong>Reviewed by</strong>
              <span class="muted">
                {paidTalkerGrade === "strong"
                  ? `${paidTalkerLabel} is strong: it acts alone, no review.`
                  : "Checks every action of a light talker before it runs: approves, corrects or stops it. Automatic: the agent's balanced strong model."}
              </span>
            </span>
            <select
              value={s.claude_review_model ?? ""}
              onchange={(e) => set({ claude_review_model: e.currentTarget.value })}
            >
              <option value="">{automaticWords(paidRoles?.reviewer ?? "", paidModels, paidGrade)}</option>
              {#each paidChoices as c (c.id)}
                <option value={c.id}>{c.label}</option>
              {/each}
              {#if s.claude_review_model && s.claude_review_model !== REVIEW_OFF && !paidChoices.some((c) => c.id === s.claude_review_model)}
                <option value={s.claude_review_model}>{s.claude_review_model} · paid (no longer offered)</option>
              {/if}
              <option value={REVIEW_OFF}>Off: the talker acts alone</option>
            </select>
          </div>
          {#if reviewWarning}
            <p class="warn paid-warn" role="alert">{reviewWarning}</p>
          {/if}
        </div>
      {/if}
      {#if s.thinker === "nemotron" && thinkers && !thinkers.nvidiaKey}
        <div class="row">
          <span>
            <strong>Your NVIDIA key</strong>
            <span class="muted">
              1. Open <a href="https://build.nvidia.com" target="_blank" rel="noreferrer">build.nvidia.com</a> and sign
              in (a free account). 2. Open any model, for example Nemotron 3.5 Lightning, and click "Get API Key". 3.
              Copy the key (it starts with nvapi-) and paste it here. It is kept in this computer's credential store.
              {#if nvidiaNote}<br />{nvidiaNote}{/if}
            </span>
          </span>
          <span class="keyrow">
            <input type="password" autocomplete="off" placeholder="nvapi-…" bind:value={nvidiaKeyText} />
            <button type="button" class="btn" disabled={!nvidiaKeyText.trim()} onclick={() => void saveNvidiaKey()}
              >Keep</button
            >
          </span>
        </div>
      {/if}
      {#if s.thinker === "nemotron"}
        <div class="row">
          <span>
            <strong>NVIDIA model</strong>
            <span class="muted">Empty: {NEMOTRON_FREE}. Any model id from build.nvidia.com works.</span>
          </span>
          <input
            value={s.talk_model ?? ""}
            placeholder={NEMOTRON_FREE}
            onchange={(e) => set({ talk_model: e.currentTarget.value.trim() })}
          />
        </div>
      {/if}
      {#if s.thinker === "local" && s.thinker_model === NEMOTRON_LOCAL && thinkers && !localNemotron}
        <p class="muted">
          {#if fetching}Fetching Nemotron 4B… {fetching.total ? Math.round((fetching.done / fetching.total) * 100) : 0}%
          {:else}Nemotron 4B is not on this computer yet.
            <button type="button" class="link" onclick={() => void fetchNemotron()}>Fetch it now</button>
            {#if guides.pullError[NEMOTRON_LOCAL]}<br />{guides.pullError[NEMOTRON_LOCAL]}{/if}
          {/if}
        </p>
      {/if}
      <div class="row">
        <span>
          <strong>Work goes to</strong>
          <span class="muted"
            >Real jobs (code, plans, files across folders, long screen jobs) are handed from the voice to a worker, and
            the worker's result is said aloud.</span
          >
        </span>
        <select
          value={workSettings(s, !!thinkers?.claude).worker}
          onchange={(e) => set({ worker: e.currentTarget.value as VoiceSettings["worker"] })}
        >
          <option value="auto"
            >Automatic (the paid agent when there is one and its limit allows, else a free agent)</option
          >
          <option value="paid">The paid agent only</option>
          <option value="free">A free agent only (one you set up in Settings, Models)</option>
          <option value="same">Same as the voice (all on one model)</option>
        </select>
      </div>
      {#if thinkers?.claude}
        <label class="row check">
          <span>
            <strong>Ask the paid model for hard questions</strong>
            <span class="muted"
              >A question the voice cannot answer goes quietly to the paid model as one small request; the voice says
              the answer.</span
            >
          </span>
          <input
            type="checkbox"
            checked={workSettings(s, true).askPaid}
            onchange={(e) => set({ ask_paid: e.currentTarget.checked })}
          />
        </label>
      {/if}
      <div class="row">
        <span>
          <strong>Who reads the screen</strong>
          <span class="muted">
            For jobs on this computer ("Hey Jagnar, reply to the last email"): a model that reads pictures looks at the
            screen after each click. Your choice; Jagnar only suggests.
            {#if voice.doing}<br />Working now: {voice.doing.goal} ({voice.doing.steps} steps, {voice.doing.by})
              <button type="button" class="link" onclick={() => void voice.stopScreen()}>Stop</button>{/if}
          </span>
        </span>
        <select value={s.screen_reader ?? ""} onchange={(e) => set({ screen_reader: e.currentTarget.value })}>
          <option value="">Suggested: automatic ({autoReader})</option>
          <option value="claude:sonnet"
            >Claude Code, Sonnet{thinkers && !thinkers.claude ? " (not installed here)" : ""}</option
          >
          <option value="claude:haiku">Claude Code, Haiku (faster, less careful)</option>
          <option value="claude:opus">Claude Code, Opus (most careful, slower)</option>
          {#each thinkers?.models ?? [] as m (m.name)}
            <option value={`local:${m.name}`}>On this computer: {m.name} ({m.gb} GB; must read pictures)</option>
          {/each}
          {#each onlineModels.filter((m) => !m.id.startsWith("nvidia/")) as m (m.id)}
            <option value={`online:${m.id}`}>Online: {m.label || m.id} (must read pictures)</option>
          {/each}
          {#if s.screen_reader && !s.screen_reader.startsWith("claude:") && ![...(thinkers?.models ?? []).map((m) => `local:${m.name}`), ...onlineModels.map((m) => `online:${m.id}`)].includes(s.screen_reader)}
            <option value={s.screen_reader}
              >{s.screen_reader.replace(/^(local|online):/, "")}{s.screen_reader.startsWith("online:nvidia/")
                ? " (NVIDIA never reads the screen: automatic is used)"
                : " (not found now)"}</option
            >
          {/if}
        </select>
      </div>
      <label class="row check">
        <span>
          <strong>Keep a log of our talks</strong>
          <span class="muted"
            >What it heard, what it did and what it said, kept on this computer only, as part of your memory (never sent
            anywhere, no pictures, anything like a password hidden). It lets you ask "what did I ask yesterday?", and
            Jagnar learns how you work from it: what it learns appears in Memory, About me, as suggestions you keep or
            delete.</span
          >
        </span>
        <input type="checkbox" checked={s.log !== false} onchange={(e) => set({ log: e.currentTarget.checked })} />
      </label>
      {#if s.log !== false}
        <div class="row">
          <span>
            <strong>Keep the log for</strong>
            <span class="muted"
              >Older days are removed.
              <button type="button" class="link" onclick={() => void clearLog()}
                >{logClear === "ask"
                  ? "Click again to clear the whole log"
                  : logClear === "done"
                    ? "Cleared"
                    : "Clear the log now"}</button
              ></span
            >
          </span>
          <select value={String(s.log_days ?? 30)} onchange={(e) => set({ log_days: Number(e.currentTarget.value) })}>
            {#each [7, 30, 90, 365] as d (d)}
              <option value={String(d)}>{d} days</option>
            {/each}
          </select>
        </div>
        <label class="row check">
          <span>
            <strong>Learn the words I'm misheard on</strong>
            <span class="muted"
              >Mishearing mostly comes from distance and the microphone: a headset, or a microphone close to you, helps
              most. When this is on, Jagnar notes from the log which words the listener writes wrongly for you and what
              you meant, and keeps them in mind when it reads what you say. Off: nothing about how you speak is learned.</span
            >
          </span>
          <input
            type="checkbox"
            checked={!!s.learn_misheard}
            onchange={(e) => set({ learn_misheard: e.currentTarget.checked, learn_misheard_set: true })}
          />
        </label>
        {#if s.misheard?.length}
          <div class="misheard">
            <span class="muted small"
              >{s.learn_misheard ? "Kept in mind" : "Learned before (not used while this is off)"}: written → meant</span
            >
            {#each s.misheard as m (m.heard)}
              <span class="pair"
                >"{m.heard}" → "{m.meant}"
                <button
                  type="button"
                  class="link"
                  aria-label={`Forget "${m.heard}"`}
                  onclick={() => set({ misheard: (s.misheard ?? []).filter((x) => x.heard !== m.heard) })}
                  >Forget</button
                ></span
              >
            {/each}
            <button type="button" class="link" onclick={() => set({ misheard: [] })}>Forget them all</button>
          </div>
        {/if}
      {/if}
      {#if s.notes?.length}
        <div class="misheard">
          <span class="muted small"
            >Notes the deciding model wrote when it fixed a turn (newest first; hints for the voice, never rules):</span
          >
          {#each s.notes as n (n.at)}
            <span class="pair"
              >{n.text}
              <button
                type="button"
                class="link"
                aria-label={`Forget the note "${n.text}"`}
                onclick={() => voice.forgetNote(n.at)}>Forget</button
              ></span
            >
          {/each}
          <button type="button" class="link" onclick={() => voice.forgetNote()}>Forget all notes</button>
        </div>
      {/if}
      {#if s.found_names?.length}
        <!-- PLAN-VOICE-HANDS 23: the answers to "which one did you mean", so the same words pick it directly. -->
        <div class="misheard">
          <span class="muted small">Names you told me which one you meant (heard → meant; newest first):</span>
          {#each s.found_names as f (f.heard)}
            <span class="pair"
              >"{f.heard}" → {f.kind}
              {f.name}
              <button
                type="button"
                class="link"
                aria-label={`Forget "${f.heard}"`}
                onclick={() => voice.forgetFoundName(f.heard)}>Forget</button
              ></span
            >
          {/each}
          <button type="button" class="link" onclick={() => voice.forgetFoundName()}>Forget all names</button>
        </div>
      {/if}
      {#if s.places?.length}
        <!-- PLAN-VOICE-HANDS 30: where the user puts reminders and tasks, by kind, so the voice asks only once. -->
        <div class="misheard">
          <span class="muted small">Where you put reminders and tasks (kind → where; newest first):</span>
          {#each s.places as p (p.kind)}
            <span class="pair"
              >{p.kind} → {p.place === "own" ? "on its own" : "with the project"}
              <button
                type="button"
                class="link"
                aria-label={`Forget "${p.kind}"`}
                onclick={() => voice.forgetPlace(p.kind)}>Forget</button
              ></span
            >
          {/each}
          <button type="button" class="link" onclick={() => voice.forgetPlace()}>Forget all places</button>
        </div>
      {/if}
      <!-- PLAN-VOICE-HANDS 25: which models may get project details (studies, kept summaries, found projects). -->
      <div class="row">
        <span>
          <strong>Project details go to</strong>
          <span class="muted"
            >A project's summary and details go only to the models ticked here; a turn about a project is handed to one
            of them. Nemotron free is off by default: NVIDIA keeps what is said under its trial terms. The free models
            are off too: many free providers keep or log what is sent to them.</span
          >
        </span>
      </div>
      <div class="misheard">
        {#each PROJECT_MODEL_PICKS as t (t)}
          <label class="pair check">
            <input
              type="checkbox"
              checked={projectModelsOf(s).includes(t)}
              onchange={(e) => {
                const now = projectModelsOf(s).filter((x) => x !== t);
                set({ project_models: e.currentTarget.checked ? [...now, t] : now });
              }}
            />
            <span>{t === "claude" ? "the paid agent" : t === "local" ? "this computer" : TALKER_NAMES[t]}</span>
          </label>
        {/each}
      </div>
      <VoiceKnows />
      <label class="row">
        <span>
          <strong>Names and words to listen for</strong>
          <span class="muted"
            >Names, sites and words you say that a listener may not know (Dhaka Post, a person's name), one per line or
            split by commas. Online hearing gets them as hints, so they are written right.</span
          >
        </span>
        <textarea
          rows="3"
          value={(s.hear_names ?? []).join("\n")}
          onchange={(e) => set({ hear_names: namesOf(e.currentTarget.value) })}></textarea>
      </label>
      <div class="row">
        <span>
          <strong>While it listens, show</strong>
          <span class="muted">So you always know when it hears you.</span>
        </span>
        <select value={s.sign} onchange={(e) => set({ sign: e.currentTarget.value as VoiceSettings["sign"] })}>
          <option value="notice">A silent desktop notice</option>
          <option value="bubble">A small bubble on top of everything</option>
        </select>
      </div>
      <div class="row">
        <span>
          <strong>Call me</strong>
          <span class="muted">What it calls you when you say "Hey Jagnar" ("Yes, boss? How can I help?").</span>
        </span>
        <input
          type="text"
          value={s.user_name}
          placeholder="Your name, or boss"
          onchange={(e) => set({ user_name: e.currentTarget.value.trim() })}
        />
      </div>
      <div class="row">
        <span>
          <strong>Personality</strong>
          <span class="muted">How it talks with you: a warm friend, a calm colleague, or just the answer.</span>
        </span>
        <select
          value={s.personality ?? "warm"}
          onchange={(e) => set({ personality: e.currentTarget.value as Personality })}
        >
          {#each PERSONALITIES as [id, label] (id)}
            <option value={id}>{label}</option>
          {/each}
        </select>
      </div>
      <label class="row check">
        <span>
          <strong>Only my voice</strong>
          <span class="muted">
            Other voices, like a TV or people around you, do not wake it and are not taken into a talk. It knows your
            voice from the times you say "Hey Jagnar" (it needs three) and keeps that on this computer only.
          </span>
        </span>
        <input
          type="checkbox"
          checked={s.only_me === true}
          onchange={(e) => set({ only_me: e.currentTarget.checked })}
        />
      </label>
      <label class="row check">
        <span>
          <strong>Hear my mood</strong>
          <span class="muted">
            It hears from your voice when you sound happy, sad, upset or tired, and answers kindly. It listens on this
            computer; only a word like "tired" goes on with what you said, never your voice.
            {#if !st.moodReady}Turning it on fetches about {st.moodMb ?? 163} MB once.{/if}
          </span>
        </span>
        <input
          type="checkbox"
          checked={s.hear_mood !== false}
          onchange={(e) => set({ hear_mood: e.currentTarget.checked })}
        />
      </label>
      <div class="row">
        <span><strong>Voice</strong></span>
        <span class="pair">
          <select value={String(s.voice)} onchange={(e) => set({ voice: Number(e.currentTarget.value) })}>
            {#each VOICE_NAMES as name, i (name)}
              <option value={String(i)}>{name.startsWith("F") ? "Female" : "Male"} {name.slice(1)}</option>
            {/each}
          </select>
          <button type="button" class="btn" disabled={!voice.ready} onclick={() => void voice.tryVoice()}>Try it</button
          >
        </span>
      </div>
      <div class="row">
        <span><strong>Speed</strong></span>
        <input
          type="range"
          min="0.8"
          max="1.4"
          step="0.05"
          value={s.speed}
          onchange={(e) => set({ speed: Number(e.currentTarget.value) })}
        />
      </div>
      <div class="row">
        <span>
          <strong>It speaks</strong>
          <span class="muted">More languages come as voices are added.</span>
        </span>
        <select value={s.speak_lang} onchange={(e) => set({ speak_lang: e.currentTarget.value })}>
          {#each SPEAK_LANGS as [code, name] (code)}<option value={code}>{name}</option>{/each}
        </select>
      </div>
      <div class="row">
        <span>
          <strong>Hearing your words</strong>
          <span class="muted">
            This computer: no key, works offline, uses more memory while you talk. Online with your own free key: hears
            better and keeps this computer light; only what you say after the wake word or into the chat's microphone is
            sent, waiting for "Hey Jagnar" stays here (with keep listening on, all speech near the computer is sent;
            silence never is). One listener at a time: if online hearing fails, Jagnar tells you why and you can switch
            by voice ("use this computer's listener").
          </span>
        </span>
        <select
          value={s.online ?? ""}
          onchange={(e) => set({ online: e.currentTarget.value as VoiceSettings["online"] })}
        >
          <option value="">This computer</option>
          <option value="groq">Groq (online, free limits)</option>
          <option value="deepgram">Deepgram (online, free credit)</option>
        </select>
      </div>
      {#if s.online === "groq" || s.online === "deepgram"}
        {@const online = s.online}
        <div class="row">
          <span>
            <strong>{online === "groq" ? "Groq" : "Deepgram"} key</strong>
            <span class="muted">
              {#if keyHave[online]}Saved on this computer.{:else}No key yet: hearing stays on this computer until one is
                saved.{/if}
              Get one free at
              <a
                href={online === "groq" ? "https://console.groq.com/keys" : "https://console.deepgram.com/"}
                target="_blank"
                rel="noreferrer">{online === "groq" ? "console.groq.com" : "console.deepgram.com"}</a
              >; it is kept in this computer's credential store with your model keys.
            </span>
          </span>
          <span class="keyrow">
            <input
              type="password"
              autocomplete="off"
              placeholder={keyHave[online] ? "Replace the key" : "Paste the key"}
              bind:value={keyText}
            />
            <button type="button" class="btn" disabled={!keyText.trim()} onclick={() => saveKey(online)}>Save</button>
          </span>
        </div>
      {/if}
      <div class="row">
        <span>
          <strong>Search for fresh facts</strong>
          <span class="muted">
            For news, weather, prices and today's events, the voice searches the web. Jagnar's own search is free and
            needs no key: the search words go to DuckDuckGo, Wikipedia, Google News and Mwmbl, a place name for the
            weather to Open-Meteo, and only when a question needs fresh facts. With your own Brave or Tavily key, or
            your own SearXNG, that is asked first. The agents' web search uses the same choice.
          </span>
        </span>
        <select
          value={s.search ?? ""}
          onchange={(e) => set({ search: e.currentTarget.value as VoiceSettings["search"] })}
        >
          <option value="">Jagnar's own search (free, no key)</option>
          <option value="brave">Brave Search (free plan)</option>
          <option value="tavily">Tavily (free credit)</option>
          <option value="searxng">Your own SearXNG</option>
          <option value="off">Off</option>
        </select>
      </div>
      {#if s.search === "brave" || s.search === "tavily"}
        {@const search = s.search}
        <div class="row">
          <span>
            <strong>{search === "brave" ? "Brave Search" : "Tavily"} key</strong>
            <span class="muted">
              {#if keyHave[search]}Saved on this computer.{:else}No key yet: Jagnar's own search is used until one is
                saved.{/if}
              Get one at
              <a
                href={search === "brave" ? "https://api-dashboard.search.brave.com/" : "https://app.tavily.com/"}
                target="_blank"
                rel="noreferrer">{search === "brave" ? "api-dashboard.search.brave.com" : "app.tavily.com"}</a
              >; it is kept in this computer's credential store with your model keys.
            </span>
          </span>
          <span class="keyrow">
            <input
              type="password"
              autocomplete="off"
              placeholder={keyHave[search] ? "Replace the key" : "Paste the key"}
              bind:value={searchKeyText}
            />
            <button
              type="button"
              class="btn"
              disabled={!searchKeyText.trim()}
              onclick={() => saveKey(search, searchKeyText).then(() => (searchKeyText = ""))}>Save</button
            >
          </span>
        </div>
      {/if}
      {#if s.search === "searxng"}
        <div class="row">
          <span>
            <strong>SearXNG address</strong>
            <span class="muted">
              Where yours runs, like http://192.168.0.10:8080. It must answer in JSON ("json" under "formats" in its
              settings.yml). Until an address is set, or when it does not answer, Jagnar's own search is used.
            </span>
          </span>
          <input
            type="url"
            placeholder="http://..."
            value={s.search_url ?? ""}
            onchange={(e) => set({ search_url: e.currentTarget.value.trim() })}
          />
        </div>
      {/if}
      <div class="row">
        <span>
          <strong>Searches and pages read</strong>
          <span class="muted">
            Kept on this computer, so the same question or page is not fetched twice: a search up to half an hour, a
            page up to 30 days.
            {webKept ? webKeptLine(webKept) : ""}
          </span>
          {#if webNote}<span class="muted" role="status">{webNote}</span>{/if}
        </span>
        <button
          type="button"
          class="btn"
          disabled={!webKept || (!webKept.searches && !webKept.pages)}
          onclick={forgetWeb}>Clear</button
        >
      </div>
      <div class="row">
        <span>
          <strong>This computer's listener</strong>
          <span class="muted">
            Extended hears you better from a distance and with accents; for the language below it fetches about
            {st.extendedMb} MB once and uses more memory.
          </span>
          {#if thinkers?.ramGb}<span class="muted">Suggested here: {listenerSuggestion(thinkers.ramGb).why}</span>{/if}
        </span>
        <select
          value={s.listener ?? "simple"}
          onchange={(e) => set({ listener: e.currentTarget.value as VoiceSettings["listener"] })}
        >
          <option value="simple">Simple</option>
          <option value="extended"
            >Extended{st.extendedReady ? "" : ` (fetches ${st.extendedToFetchMb ?? st.extendedMb} MB)`}</option
          >
        </select>
      </div>
      <div class="row">
        <span>
          <strong>Clean room noise</strong>
          <span class="muted">
            Takes fans, keyboards and room hiss out of the microphone before it listens. Strong cleans more and costs
            more; it fetches {st.strongNoiseMb ?? 10} MB once.
          </span>
        </span>
        <select
          value={s.noise || (s.denoise === false ? "off" : "light")}
          onchange={(e) => set({ noise: e.currentTarget.value as VoiceSettings["noise"] })}
        >
          <option value="off">Off</option>
          <option value="light">Light</option>
          <option value="strong">Strong{st.strongNoiseReady ? "" : ` (fetches ${st.strongNoiseMb ?? 10} MB)`}</option>
        </select>
      </div>
      <div class="row">
        <span>
          <strong>Pause before it answers</strong>
          <span class="muted">Shorter pauses are part of what you say, so you can brief it for minutes.</span>
        </span>
        <select value={String(s.pause_ms ?? 1500)} onchange={(e) => set({ pause_ms: Number(e.currentTarget.value) })}>
          <option value="1000">1 second</option>
          <option value="1500">1.5 seconds</option>
          <option value="2500">2.5 seconds</option>
          <option value="4000">4 seconds (long briefs)</option>
        </select>
      </div>
      <div class="row">
        <span><strong>It listens for</strong></span>
        <select value={s.listen_lang} onchange={(e) => set({ listen_lang: e.currentTarget.value })}>
          {#each LISTEN_LANGS as [code, name] (code)}<option value={code}>{name}</option>{/each}
        </select>
      </div>
      <div class="row">
        <span>
          <strong>Stop it while it talks by</strong>
          <span class="muted">With speakers it would hear itself, so only "Hey Jagnar" stops it.</span>
        </span>
        <select
          value={s.barge_in}
          onchange={(e) => set({ barge_in: e.currentTarget.value as VoiceSettings["barge_in"] })}
        >
          <option value="wake">Saying "Hey Jagnar" (speakers)</option>
          <option value="any">Just talking (headphones)</option>
        </select>
      </div>
      <div class="row">
        <span><strong>Microphone</strong></span>
        <select value={s.mic} onchange={(e) => set({ mic: e.currentTarget.value })}>
          <option value="">Automatic (a headset you use, else the system's default)</option>
          {#each st.devices?.inputs ?? [] as d (d)}<option value={d}>{d}</option>{/each}
        </select>
      </div>
      <div class="row">
        <span><strong>Speaker</strong></span>
        <select value={s.speaker} onchange={(e) => set({ speaker: e.currentTarget.value })}>
          <option value="">The system's default</option>
          {#each st.devices?.outputs ?? [] as d (d)}<option value={d}>{d}</option>{/each}
        </select>
      </div>
      <div class="row">
        <span>
          <strong>It stops listening after</strong>
          <span class="muted">Quiet for this long, the talk ends; say "Hey Jagnar" to start again.</span>
        </span>
        <select value={String(s.quiet_ms)} onchange={(e) => set({ quiet_ms: Number(e.currentTarget.value) })}>
          <option value="5000">5 seconds</option>
          <option value="8000">8 seconds</option>
          <option value="15000">15 seconds</option>
          <option value="30000">30 seconds</option>
        </select>
      </div>
      <div class="row">
        <span>
          <strong>It waits for your yes or no</strong>
          <span class="muted"
            >When a job asks before it acts, the microphone stays open this long after the question is said.</span
          >
        </span>
        <select
          value={String(s.answer_wait ?? 30)}
          onchange={(e) => set({ answer_wait: Number(e.currentTarget.value) })}
        >
          <option value="15">15 seconds</option>
          <option value="30">30 seconds</option>
          <option value="60">1 minute</option>
          <option value="120">2 minutes</option>
        </select>
      </div>
      {#if st.running}
        <div class="actions">
          <button type="button" class="btn" onclick={() => void voice.mute(!st.muted)}>
            {st.muted ? "Unmute" : "Mute"} the microphone
          </button>
        </div>
      {/if}
    </div>
  {/if}
{:else}
  <p class="intro">Looking at this computer's voice…</p>
{/if}

<style>
  .nemotron-try .btn.bad {
    border-color: var(--qx-status-failed);
  }
  h2 {
    margin: 18px 20px 4px;
    font-size: 16px;
  }

  .intro {
    margin: 0 20px 14px;
    color: var(--qx-text-secondary);
    font-size: 12.5px;
  }

  .warn {
    color: var(--qx-status-failed);
  }

  .auto {
    display: flex;
    gap: 10px;
    align-items: flex-start;
    margin: 12px 20px;
    cursor: pointer;
    font-size: 12.5px;
  }

  .auto > span,
  .row > span:first-child {
    display: grid;
    gap: 2px;
  }

  .card {
    display: grid;
    gap: 12px;
    margin: 0 20px 12px;
    padding: 12px 14px;
    border: 1px solid var(--qx-border);
    border-radius: 8px;
    background: var(--qx-bg-raised);
    font-size: 12.5px;
  }

  .card.off .row {
    opacity: 0.55;
  }

  .row {
    display: flex;
    gap: 12px;
    align-items: center;
    justify-content: space-between;
  }

  .pair {
    display: flex;
    gap: 8px;
    align-items: center;
  }

  .check {
    cursor: pointer;
  }

  .misheard {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 6px 14px;
    padding: 4px 0 8px;
  }

  .small {
    font-size: 0.9em;
  }

  .muted {
    color: var(--qx-text-secondary);
  }

  .paid {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 8px 0 4px;
    border-top: 1px solid var(--qx-border);
  }

  .paid-warn {
    margin: 0;
  }

  .paid-head {
    margin: 0;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .link {
    padding: 0;
    border: 0;
    background: none;
    color: var(--qx-accent, #3b82f6);
    cursor: pointer;
    font: inherit;
    text-decoration: underline;
  }

  .bar {
    height: 6px;
    border-radius: 3px;
    background: var(--qx-border);
    overflow: hidden;
  }

  .fill {
    height: 100%;
    background: var(--qx-accent, #3b82f6);
    transition: width 0.3s;
  }

  select {
    max-width: 260px;
  }
  textarea {
    width: 260px;
    font: inherit;
    resize: vertical;
  }
  .keyrow {
    display: flex;
    gap: 6px;
  }
  .keyrow input {
    min-width: 220px;
  }
</style>
