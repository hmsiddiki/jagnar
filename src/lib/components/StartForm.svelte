<script lang="ts">
  /**
   * Runner v2's start form (docs/RUNNER-V2.md section 9): what the check before the run proposes, answered once and
   * signed once. Shown only for a plan the core keeps as a v2 plan; for any other plan file it shows nothing.
   */
  import { api, errorText, type Project } from "$lib/api";
  import { planner } from "$lib/stores/planner.svelte";
  import {
    afterChange,
    allowAll,
    asked,
    chatWho,
    choicesFor,
    foundIn,
    emptyDraft,
    heldLine,
    laterItems,
    leftItems,
    defaultOf,
    missing,
    needsReading,
    optionsOf,
    sections,
    signedLine,
    stepsWithoutCheck,
    toAnswers,
    toChatDraft,
    valueNames,
    withChoice,
    withValue,
    type Draft,
    type StartForm,
    type StartScope,
  } from "$lib/plan/startForm";
  import { formRound, samePlan, type PlanAt } from "$lib/plan/startFormFlow";

  interface Props {
    project: Project;
    file: string;
    /** The agent and model that read the plan for the form (the run's check model). */
    agentId: string;
    model: string;
    /** The form was signed: the run may start. */
    onsigned?: () => void;
    /** The plan's judge read the plan: the plan now has its record (the Plan screen shows "Open judge"). */
    onread?: () => void;
    /** The core keeps this plan as a v2 plan (bindable: the run panel then offers no v1 check beside the form). */
    isV2?: boolean;
    /** The steps the run is limited to: items only for other steps are folded under "For later steps" and need no
     * answer now. Absent: the whole plan. */
    scope?: StartScope;
  }

  let { project, file, agentId, model, onsigned, onread, scope, isV2 = $bindable(false) }: Props = $props();

  let form = $state<StartForm | null>(null);
  /** The plan's judge has not read the plan yet: it reads it before the form is prepared. */
  let needsRead = $state(false);
  let draft = $state<Draft>(emptyDraft());
  /** The plans (project id and file) whose form is being read or signed, and whose chat is being answered: kept per
   * plan, since this form shows whichever plan is in view. */
  let busyOn = $state<string[]>([]);
  let chattingOn = $state<string[]>([]);
  const keyOf = (at: PlanAt) => `${at.projectId}\n${at.file}`;
  let busy = $derived(busyOn.includes(keyOf({ projectId: project.id, file })));
  let error = $state("");
  /** F58: what signing did to a run that waited for the form (it goes on, or why it could not). */
  let went = $state("");
  /** The owner's message in the form's chat, and whether the plan agent is answering it. */
  /** The password boxes the owner has chosen to show, by item and name. */
  let revealed = $state<Record<string, boolean>>({});
  let said = $state("");
  let chatting = $derived(chattingOn.includes(keyOf({ projectId: project.id, file })));
  let left = $derived(form ? missing(form, draft) : []);

  /** The plan in view now. A call that waits (the plan agent above all) keeps the plan it began for: the owner may
   * open another project meanwhile, and its answer must not land in that one's form. */
  const shown = (): PlanAt => ({ projectId: project.id, file });

  async function load(keep = false) {
    const at = shown();
    try {
      const r = await api.planRun.startForm(at.projectId, at.file, scope);
      if (!samePlan(at, shown())) return;
      isV2 = r.plan;
      needsRead = !!r.needsRead;
      const before = keep ? form : null;
      form = r.form;
      if (form) draft = afterChange(before, form, draft);
      if (needsRead && form?.status === "signed") void readSigned();
    } catch {
      if (!samePlan(at, shown())) return;
      isV2 = false;
      form = null;
    }
  }

  /** One round with the plan agent for the plan in view, `title` naming its session. */
  function round(
    title: string,
    prompt: (at: PlanAt) => Promise<string>,
    save: (at: PlanAt, text: string) => Promise<StartForm>,
  ) {
    const p = project;
    return formRound(
      shown(),
      {
        prompt,
        ask: async (_at, text) => (await planner.ask(p, text, model, title, { agentId, lean: true, quiet: true })).text,
        save,
      },
      shown,
    );
  }

  $effect(() => {
    void project.id;
    void file;
    draft = emptyDraft();
    void load();
  });

  // The run's chosen steps changed: which items are asked now changes with them (answers typed so far stay).
  let scopeKey = $derived(scope ? `${scope.ranges}|${scope.onlyStep}` : "");
  $effect(() => {
    void scopeKey;
    void load(true);
  });

  /** The plan's judge reads the plan and sets up its steps (once per plan). Answers whether the plan is still in view. */
  let readingOn = $state<string[]>([]);
  let reading = $derived(readingOn.includes(keyOf({ projectId: project.id, file })));
  async function judgeRead(): Promise<boolean> {
    const at = shown();
    const key = keyOf(at);
    if (readingOn.includes(key)) return false;
    readingOn = [...readingOn, key];
    try {
      const p = project;
      const q = await api.planRun.judgeReadPrompt(at.projectId, at.file);
      const a = (
        await planner.ask(p, q, model, "The plan's judge reads the plan", { agentId, lean: true, quiet: true })
      ).text;
      await api.planRun.judgeReadTake(at.projectId, at.file, a);
      onread?.();
      if (!samePlan(at, shown())) return false;
      needsRead = false;
      return true;
    } finally {
      readingOn = readingOn.filter((k) => k !== key);
    }
  }

  /** A plan whose form was signed before its judge read it (set up by an earlier version): the judge reads it now,
   * once; the answers given stay. */
  async function readSigned() {
    error = "";
    try {
      await judgeRead();
    } catch (e) {
      error = errorText(e);
    }
  }

  async function propose() {
    const key = keyOf(shown());
    busyOn = [...busyOn, key];
    error = "";
    try {
      // The plan's judge reads the plan first and sets up its steps; the form is made from what it wrote.
      if (needsRead && !(await judgeRead())) return;
      const r = await round(
        "Before the run: the start form",
        (at) => api.planRun.startFormPrompt(at.projectId, at.file),
        (at, text) => api.planRun.startFormPropose(at.projectId, at.file, text),
      );
      if (!r.stillShown) return;
      form = r.form;
      draft = emptyDraft();
    } catch (e) {
      error = errorText(e);
    } finally {
      busyOn = busyOn.filter((k) => k !== key);
    }
  }

  /** The owner's message in the form's chat: the plan agent answers; a change it proposes waits for a yes there. */
  async function send() {
    const words = said.trim();
    if (!form || !words) return;
    const key = keyOf(shown());
    const unsigned = toChatDraft(form, draft);
    chattingOn = [...chattingOn, key];
    error = "";
    try {
      const r = await round(
        "Before the run: the start form's chat",
        (at) => api.planRun.startFormChatPrompt(at.projectId, at.file, words, unsigned),
        (at, text) => api.planRun.startFormChat(at.projectId, at.file, words, text),
      );
      if (!r.stillShown) return;
      draft = afterChange(form, r.form, draft);
      form = r.form;
      said = "";
    } catch (e) {
      error = errorText(e);
    } finally {
      chattingOn = chattingOn.filter((k) => k !== key);
    }
  }

  async function sign() {
    if (!form || left.length) return;
    const key = keyOf(shown());
    busyOn = [...busyOn, key];
    error = "";
    try {
      const at = shown();
      const answers = toAnswers(form, draft);
      // His own words on a step only he can do are read once into one of the three ways (leave it open, skip it, do
      // it); words that say none of them are asked again, never guessed.
      for (const { item, said } of needsReading(form, draft)) {
        const q = await api.planRun.startFormModePrompt(at.projectId, at.file, item.id, said);
        const a = (
          await planner.ask(project, q, model, "Reading an owner-step answer", { agentId, lean: true, quiet: true })
        ).text;
        const { mode } = await api.planRun.startFormMode(a);
        if (!mode) {
          error = `"${item.words}": say whether the run should leave the step open for you, skip it, or do it.`;
          return;
        }
        const own = answers.find((x) => x.id === item.id);
        if (own) own.mode = mode;
      }
      const signed = await api.planRun.startFormSign(at.projectId, at.file, answers, scope);
      if (!samePlan(at, shown())) return;
      form = signed;
      went = signed.goesOn === undefined ? "" : (signed.text ?? "").trim();
      // The typed values are gone from the window once the core has them.
      revealed = {};
      draft = emptyDraft();
      onsigned?.();
    } catch (e) {
      error = errorText(e);
    } finally {
      busyOn = busyOn.filter((k) => k !== key);
    }
  }
</script>

{#snippet later(f: StartForm)}
  {#if laterItems(f).length}
    <details class="later">
      <summary>For later steps ({laterItems(f).length})</summary>
      <p class="hint">Not part of this run's steps: nothing to answer now. They are asked when a run reaches them.</p>
      {#each laterItems(f) as it (it.id)}
        <div class="item">
          <div class="words">
            {it.words}{#if it.steps.length}<span class="steps"> · step {it.steps.join(", ")}</span>{/if}
          </div>
        </div>
      {/each}
    </details>
  {/if}
{/snippet}

{#snippet leftToSteps(f: StartForm)}
  {#if leftItems(f).length}
    <details class="later">
      <summary>Left to the steps ({leftItems(f).length})</summary>
      <p class="hint">
        Easy to change later, so the steps pick these themselves and record each as a decision. Nothing to answer; you
        may still give your own answer.
      </p>
      {#each leftItems(f) as it (it.id)}
        <div class="item">
          <div class="words">
            {it.words}{#if it.steps.length}<span class="steps"> · step {it.steps.join(", ")}</span>{/if}
          </div>
          <div class="hint">Default: {defaultOf(it)}</div>
          <label class="secret">
            <span>Your answer instead</span>
            <input
              type="text"
              autocomplete="off"
              value={draft.values[it.id]?.answer ?? ""}
              oninput={(e) => {
                const v = e.currentTarget.value;
                draft = withValue(withChoice(draft, it.id, v.trim() ? "given" : "skip"), it.id, "answer", v);
              }}
            />
          </label>
        </div>
      {/each}
    </details>
  {/if}
{/snippet}

{#if isV2}
  <div class="start-form">
    <strong>Start form</strong>
    {#if !form}
      <p class="hint">
        One form before the run: what it may do, the logins and secrets it needs and the checks it runs. You answer it
        once; nothing in it is asked again.
      </p>
      <button type="button" onclick={propose} disabled={busy}>{busy ? "Reading the plan…" : "Prepare the form"}</button>
    {:else if form.status === "signed"}
      <p class="hint">{signedLine(form)}</p>
      {#if reading}
        <p class="hint">The plan's judge is reading the plan and setting up its steps…</p>
      {:else if needsRead}
        <button type="button" onclick={readSigned}>Let the judge read the plan</button>
      {/if}
      {@render later(form)}
    {:else}
      {#each sections(form) as part (part.kind)}
        <section>
          <h4>{part.title}</h4>
          <p class="hint">{part.hint}</p>
          {#each part.items as it (it.id)}
            <div class="item">
              <div class="words">
                {it.words}{#if it.steps.length}<span class="steps"> · step {it.steps.join(", ")}</span>{/if}
              </div>
              {#if it.why}<div class="hint why">{it.why}</div>{/if}
              {#if choicesFor(it.kind, foundIn(it)).length}
                <div class="choices">
                  {#each choicesFor(it.kind, foundIn(it)) as [choice, label] (choice)}
                    <label>
                      <input
                        type="radio"
                        name={`start-${it.id}`}
                        checked={draft.choices[it.id] === choice}
                        onchange={() => (draft = withChoice(draft, it.id, choice))}
                      />
                      {label}
                    </label>
                  {/each}
                </div>
              {/if}
              {#if draft.choices[it.id] === "given"}
                {#if it.kind === "choice"}
                  {#if optionsOf(it).length}
                    <div class="choices options">
                      {#each optionsOf(it) as option (option)}
                        <button
                          type="button"
                          class:on={draft.values[it.id]?.answer === option}
                          onclick={() => (draft = withValue(draft, it.id, "answer", option))}>{option}</button
                        >
                      {/each}
                    </div>
                  {/if}
                  <label class="secret">
                    <span>Your answer</span>
                    <input
                      type="text"
                      autocomplete="off"
                      value={draft.values[it.id]?.answer ?? ""}
                      oninput={(e) => (draft = withValue(draft, it.id, "answer", e.currentTarget.value))}
                    />
                  </label>
                {:else}
                  {#each valueNames(it) as name (name)}
                    <label class="secret">
                      <span>{name}</span>
                      <input
                        type={revealed[`${it.id}:${name}`] ? "text" : "password"}
                        autocomplete="off"
                        value={draft.values[it.id]?.[name] ?? ""}
                        oninput={(e) => (draft = withValue(draft, it.id, name, e.currentTarget.value))}
                      />
                      <button
                        type="button"
                        class="eye"
                        aria-label={revealed[`${it.id}:${name}`] ? `Hide ${name}` : `Show ${name}`}
                        aria-pressed={!!revealed[`${it.id}:${name}`]}
                        title={revealed[`${it.id}:${name}`] ? "Hide" : "Show"}
                        onclick={() =>
                          (revealed = { ...revealed, [`${it.id}:${name}`]: !revealed[`${it.id}:${name}`] })}
                        >{revealed[`${it.id}:${name}`] ? "Hide" : "Show"}</button
                      >
                    </label>
                  {/each}
                {/if}
              {/if}
            </div>
          {/each}
        </section>
      {/each}
      {#if stepsWithoutCheck(form).length}
        <p class="hint">
          No check the runner can run for step {stepsWithoutCheck(form)
            .map((s) => s.number)
            .join(", ")}: they go to your review list after the run.
        </p>
      {/if}
      {@render leftToSteps(form)}
      {#if !asked(form).length}
        <p class="hint">The run needs nothing from you beyond the project. Confirm, then start the run.</p>
      {/if}
      <div class="actions">
        {#if form.items.some((i) => i.kind === "grant" || i.kind === "check")}
          <button type="button" onclick={() => form && (draft = allowAll(form, draft))} disabled={busy}>
            Allow all proposed
          </button>
        {/if}
        <button type="button" class="primary" onclick={sign} disabled={busy || left.length > 0}>Confirm</button>
        {#if form.signedAt == null}
          <button type="button" onclick={propose} disabled={busy}>Read the plan again</button>
        {/if}
      </div>
      {#if left.length}
        <p class="hint">Before signing: {left.join("; ")}</p>
      {/if}
      {@render later(form)}
      <section class="chat">
        <h4>Talk about the form</h4>
        <p class="hint">
          Ask about any item. The plan agent answers what it can settle, says which ones are yours to pick and why, and
          can reword, drop or add an item or change its answers; a change shows in the form after you say yes here.
        </p>
        {#each form.chat as line, i (i)}
          <div class="line" class:owner={line.who === "owner"}>
            <span class="who">{chatWho(line)}:</span>
            {line.words}
          </div>
        {/each}
        {#if heldLine(form)}<p class="hint held">{heldLine(form)}</p>{/if}
        <div class="say">
          <textarea
            rows="2"
            placeholder="Ask about an item, or say what to change"
            bind:value={said}
            disabled={chatting}
            onkeydown={(e) => {
              if (e.key === "Enter" && !e.shiftKey) {
                e.preventDefault();
                void send();
              }
            }}></textarea>
          <button type="button" onclick={send} disabled={chatting || busy || !said.trim()}>
            {chatting ? "Answering…" : "Send"}
          </button>
        </div>
      </section>
    {/if}
    {#if went}<p class="hint">{went}</p>{/if}
    {#if error}<p class="error">{error}</p>{/if}
  </div>
{/if}

<style>
  .start-form {
    margin-top: var(--qx-space-3);
    padding: var(--qx-space-3);
    border: 1px solid color-mix(in srgb, var(--qx-accent) 40%, var(--qx-border));
    border-radius: var(--qx-radius-card);
  }
  h4 {
    margin: var(--qx-space-3) 0 0;
  }
  .hint {
    margin: var(--qx-space-2) 0;
    color: var(--qx-text-secondary);
    font-size: var(--qx-text-small);
  }
  .item {
    padding: var(--qx-space-2) 0;
    border-top: 1px solid var(--qx-border);
  }
  .steps {
    color: var(--qx-text-secondary);
  }
  .why {
    margin: 0;
  }
  .choices {
    display: flex;
    gap: var(--qx-space-3);
  }
  .secret {
    display: flex;
    gap: var(--qx-space-2);
    align-items: center;
    margin-top: var(--qx-space-2);
  }
  .options button.on {
    border-color: var(--qx-accent);
  }
  .eye {
    padding: 0 var(--qx-space-2);
  }
  .actions {
    display: flex;
    gap: var(--qx-space-2);
    margin-top: var(--qx-space-3);
  }
  .error {
    color: var(--qx-danger, #c33);
  }
  .chat .line {
    margin: var(--qx-space-2) 0;
    white-space: pre-wrap;
  }
  .chat .who {
    color: var(--qx-text-secondary);
  }
  .chat .line.owner .who {
    color: var(--qx-accent);
  }
  .held {
    font-style: italic;
  }
  .say {
    display: flex;
    gap: var(--qx-space-2);
    align-items: flex-end;
  }
  .say textarea {
    flex: 1;
    resize: vertical;
  }
</style>
