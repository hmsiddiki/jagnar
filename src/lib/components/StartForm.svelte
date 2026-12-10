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
    chatWho,
    choicesFor,
    foundIn,
    emptyDraft,
    heldLine,
    missing,
    sections,
    signedLine,
    stepsWithoutCheck,
    toAnswers,
    withChoice,
    withValue,
    type Draft,
    type StartForm,
  } from "$lib/plan/startForm";

  interface Props {
    project: Project;
    file: string;
    /** The agent and model that read the plan for the form (the run's check model). */
    agentId: string;
    model: string;
    /** The form was signed: the run may start. */
    onsigned?: () => void;
    /** The core keeps this plan as a v2 plan (bindable: the run panel then offers no v1 check beside the form). */
    isV2?: boolean;
  }

  let { project, file, agentId, model, onsigned, isV2 = $bindable(false) }: Props = $props();

  let form = $state<StartForm | null>(null);
  let draft = $state<Draft>(emptyDraft());
  let busy = $state(false);
  let error = $state("");
  /** The owner's message in the form's chat, and whether the plan agent is answering it. */
  let said = $state("");
  let chatting = $state(false);
  let left = $derived(form ? missing(form, draft) : []);

  async function load() {
    try {
      const r = await api.planRun.startForm(project.id, file);
      isV2 = r.plan;
      form = r.form;
      if (form) draft = afterChange(null, form, draft);
    } catch {
      isV2 = false;
      form = null;
    }
  }

  $effect(() => {
    void project.id;
    void file;
    draft = emptyDraft();
    void load();
  });

  async function propose() {
    busy = true;
    error = "";
    try {
      const prompt = await api.planRun.startFormPrompt(project.id, file);
      const r = await planner.ask(project, prompt, model, "Before the run: the start form", {
        agentId,
        lean: true,
        quiet: true,
      });
      form = await api.planRun.startFormPropose(project.id, file, r.text);
      draft = emptyDraft();
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = false;
    }
  }

  /** The owner's message in the form's chat: the plan agent answers; a change it proposes waits for a yes there. */
  async function send() {
    const words = said.trim();
    if (!form || !words) return;
    chatting = true;
    error = "";
    try {
      const prompt = await api.planRun.startFormChatPrompt(project.id, file, words);
      const r = await planner.ask(project, prompt, model, "Before the run: the start form's chat", {
        agentId,
        lean: true,
        quiet: true,
      });
      const after = await api.planRun.startFormChat(project.id, file, words, r.text);
      draft = afterChange(form, after, draft);
      form = after;
      said = "";
    } catch (e) {
      error = errorText(e);
    } finally {
      chatting = false;
    }
  }

  async function sign() {
    if (!form || left.length) return;
    busy = true;
    error = "";
    try {
      form = await api.planRun.startFormSign(project.id, file, toAnswers(form, draft));
      // The typed values are gone from the window once the core has them.
      draft = emptyDraft();
      onsigned?.();
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = false;
    }
  }
</script>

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
                {#each it.secrets as name (name)}
                  <label class="secret">
                    <span>{name}</span>
                    <input
                      type="password"
                      autocomplete="off"
                      value={draft.values[it.id]?.[name] ?? ""}
                      oninput={(e) => (draft = withValue(draft, it.id, name, e.currentTarget.value))}
                    />
                  </label>
                {/each}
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
      {#if !form.items.length}
        <p class="hint">The run needs nothing from you beyond the project. Sign to start.</p>
      {/if}
      <div class="actions">
        {#if form.items.some((i) => i.kind === "grant" || i.kind === "check")}
          <button type="button" onclick={() => form && (draft = allowAll(form, draft))} disabled={busy}>
            Allow all proposed
          </button>
        {/if}
        <button type="button" class="primary" onclick={sign} disabled={busy || left.length > 0}>Sign once</button>
        <button type="button" onclick={propose} disabled={busy}>Read the plan again</button>
      </div>
      {#if left.length}
        <p class="hint">Before signing: {left.join("; ")}</p>
      {/if}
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
            }}
          ></textarea>
          <button type="button" onclick={send} disabled={chatting || busy || !said.trim()}>
            {chatting ? "Answering…" : "Send"}
          </button>
        </div>
      </section>
    {/if}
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
