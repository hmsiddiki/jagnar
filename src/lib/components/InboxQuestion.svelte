<script lang="ts">
  import PlainText from "./PlainText.svelte";
  /**
   * One Inbox question with its answer form (24u part 4). Used in the Inbox, and later by the window a desktop
   * notification opens, so a question is answered the same way everywhere. The first answer anywhere counts.
   */
  import { inbox, type AnswerChoice, type InboxItem } from "$lib/stores/inbox.svelte";
  import HoldCardView from "./HoldCardView.svelte";
  import AskChat from "./AskChat.svelte";
  import type { AskQuestion } from "$lib/plan/askChat";
  import { projects } from "$lib/stores/projects.svelte";
  import { settings } from "$lib/stores/settings.svelte";
  import { providerById } from "$lib/agents/providers";
  import { defaultPlannerModel } from "$lib/stores/planner.svelte";
  import V2Card from "./V2Card.svelte";
  import { v2Form } from "$lib/plan/v2Card";
  import AgentQuestionCard from "./AgentQuestionCard.svelte";
  import { chatCardAnswer, chatCardForm } from "$lib/agent/inboxCard";

  let { item, onopen }: { item: InboxItem; onopen?: (item: InboxItem) => void } = $props();

  // Runner v2's cards (a blocker, a plan change) are answered with their own answers, so the answer acts on the run.
  const v2 = $derived(v2Form(item));
  // A chat's question card (PLAN-JUDGE-CHAT 4): the same card as in the chat; its answers go to the chat's agent.
  const chatCard = $derived(chatCardForm(item));

  let text = $state("");
  let busy = $state(false);
  let late = $state(false);

  // A question the run asks in words gets a short talk (owner 2026-12-02): the owner answers in his own words,
  // it asks back when unclear, and the verdict it settles on goes to the run as the answer.
  const projectId = $derived(item.source?.projectId ?? item.open?.projectId ?? "");
  const project = $derived(projects.list.find((p) => p.id === projectId) ?? null);
  const provider = $derived(providerById(settings.value.agent));
  // Set at once (not in an effect), so the chat's first line already sees the question.
  // svelte-ignore state_referenced_locally
  let talkQs = $state<AskQuestion[]>([{ id: "q1", text: item.text || item.title }]);
  const talks = $derived(!!item.form?.text && !item.form?.secret && !!project && !!item.form?.choices?.[0]);

  async function settled(q: AskQuestion) {
    if (!q.verdict || busy) return;
    busy = true;
    late = !(await inbox.answer(item.id, { choice: choices[0].id, text: q.verdict }));
    busy = false;
  }

  async function sendCard(answers: Record<string, string>) {
    if (busy) return;
    busy = true;
    late = !(await inbox.answer(item.id, chatCardAnswer(answers)));
    busy = false;
  }

  async function send(choice: AnswerChoice) {
    if (busy) return;
    busy = true;
    late = !(await inbox.answer(item.id, { choice, text: item.form?.secret ? "" : text.trim() }));
    busy = false;
  }

  // n1: typed words are an answer of their own ("Send answer"); the quick answers stay beside it.
  const typed = $derived(text.trim().length > 0);
  const choices = $derived(item.form?.choices ?? []);
  const shownChoices = $derived(typed ? choices.filter((c, i) => i !== 0) : choices);

  function keydown(e: KeyboardEvent) {
    if (e.key === "Enter" && !e.shiftKey && !e.isComposing && typed && choices[0]) {
      e.preventDefault();
      void send(choices[0].id);
    }
  }
</script>

{#if v2}
  <V2Card {item} form={v2} {onopen} />
{:else if chatCard}
  <div class="question">
    {#if chatCard.chat}<p class="why">In the chat {chatCard.chat}</p>{/if}
    <AgentQuestionCard
      questions={chatCard.questions}
      status="pending"
      ended={chatCard.ended}
      onanswer={(a) => void sendCard(a)}
    />
    {#if late}<p class="late">Already answered somewhere else, or the chat could not take it.</p>{/if}
  </div>
{:else}
  <div class="question">
    {#if item.form?.card}
      <HoldCardView
        card={item.form.card}
        {projectId}
        onadmin={(t) => {
          text = t;
          if (choices[0]) void send(choices[0].id);
        }}
      />
    {:else if item.text}<p class="why"><PlainText text={item.text} /></p>{/if}
    {#if item.form?.secret}
      <p class="secret">
        This asks for a login or password. Type it in the run panel of the plan, so it is kept as a private detail and
        never shown here.
      </p>
    {:else if talks && project}
      <AskChat
        {project}
        bind:questions={talkQs}
        context={`A plan run in the project ${project.name} is going on and asks this: ${item.text || item.title}`}
        model={defaultPlannerModel(provider)}
        agentId={provider.id}
        single
        name={`inbox-${item.id}`}
        onverdict={(q) => void settled(q)}
        autoRead={!!settings.value.readInboxQuestions}
      />
    {:else if item.form?.text}
      <textarea
        rows={typed ? 3 : 2}
        aria-label="Your answer"
        placeholder={item.form.text}
        bind:value={text}
        disabled={busy}
        onkeydown={keydown}
        title="Enter sends, Shift+Enter starts a new line"></textarea>
    {/if}
    <div class="choices">
      {#if typed && choices[0]}
        <button type="button" class="primary" disabled={busy} onclick={() => send(choices[0].id)}
          >{item.kind === "reminder" ? "Remind me then" : "Send answer"}</button
        >
      {/if}
      {#each shownChoices as c, i (c.id)}
        <button
          type="button"
          class:primary={!typed && i === 0}
          title={c.hint}
          disabled={busy}
          onclick={() => send(c.id)}>{c.label}</button
        >
      {/each}
      {#if item.open && onopen}
        <button type="button" class="link" onclick={() => onopen?.(item)}>{item.open.label || "Open"}</button>
      {/if}
    </div>
    {#if late}<p class="late">Already answered somewhere else.</p>{/if}
  </div>
{/if}

<style>
  .question {
    margin: 4px 0 0 70px;
  }

  .why,
  .secret,
  .late {
    margin: 0 0 6px;
    color: var(--qx-text-secondary);
    white-space: pre-wrap;
  }

  .late {
    color: var(--qx-status-waiting);
  }

  textarea {
    display: block;
    resize: vertical;
    width: 100%;
    box-sizing: border-box;
    padding: 4px 8px;
    margin-bottom: 6px;
    border: 1px solid var(--qx-border);
    border-radius: 6px;
    background: var(--qx-bg-window);
    color: inherit;
    font: inherit;
  }

  .choices {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    align-items: center;
  }

  button {
    padding: 3px 10px;
    border: 1px solid var(--qx-border);
    border-radius: 6px;
    background: transparent;
    color: inherit;
    font: inherit;
    cursor: pointer;
  }

  button.primary {
    background: var(--qx-accent);
    border-color: var(--qx-accent);
    color: #fff;
  }

  button.link {
    border: none;
    padding: 0;
    color: var(--qx-accent);
  }

  button:disabled {
    opacity: 0.6;
    cursor: default;
  }
</style>
