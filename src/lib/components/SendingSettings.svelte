<script lang="ts">
  /**
   * Settings → Notifications → Email and SMS (T2): how the shown machine tells the owner about tasks and reminders
   * that ask for it, sent by that machine itself (so it works with the PC off). Email: the owner's mailbox or any SMTP
   * login. SMS: Twilio, or any gateway with an HTTP address (its own field names, and any other fields it wants).
   * Passwords, tokens and fields marked secret are kept in that machine's secret store and never shown again.
   */
  import Plus from "@lucide/svelte/icons/plus";
  import X from "@lucide/svelte/icons/x";
  import { errorText } from "$lib/api";
  import { settings } from "$lib/stores/settings.svelte";
  import { shownPlace } from "$lib/remote";
  import { tasks, type Sending, type SendingShown } from "$lib/stores/tasks.svelte";

  let shown = $state<SendingShown | null>(null);
  let s = $state<Sending | null>(null);
  /** Secret values typed now (empty: keep the one there). */
  let typed = $state<Record<string, string>>({});
  let forget = $state<string[]>([]);
  let note = $state("");
  let error = $state("");
  let busy = $state(false);
  let missing = $state(false);
  const place = $derived((void settings.machine, shownPlace()));

  async function load() {
    const got = await tasks.sending();
    missing = !got;
    shown = got;
    s = got ? structuredClone($state.snapshot(got.sending)) : null;
    typed = {};
    forget = [];
  }

  $effect(() => {
    void settings.machine;
    void load();
  });

  const kept = (name: string) => !!shown?.kept.includes(name) && !forget.includes(name);

  async function save(): Promise<boolean> {
    if (!s) return false;
    busy = true;
    error = "";
    note = "";
    try {
      shown = await tasks.saveSending($state.snapshot(s) as Sending, $state.snapshot(typed), $state.snapshot(forget));
      s = structuredClone($state.snapshot(shown.sending));
      typed = {};
      forget = [];
      note = "Saved.";
      return true;
    } catch (e) {
      error = errorText(e);
      return false;
    } finally {
      busy = false;
    }
  }

  async function test(way: "email" | "sms") {
    if (!(await save())) return;
    busy = true;
    note = way === "email" ? "Sending a test email…" : "Sending a test SMS…";
    try {
      note = await tasks.testSending(way);
    } catch (e) {
      note = "";
      error = errorText(e);
    } finally {
      busy = false;
    }
  }
</script>

<h3>Email and SMS</h3>
<p class="muted">
  Tasks and reminders can also reach you by email or SMS (tick it on each one). {place === "this computer"
    ? "This computer"
    : place} sends them itself, so they come with your PC off. Passwords and secret fields are kept in its secret store and
  never shown again.
</p>

{#if missing}
  <p class="muted">The Jagnar on {place} is older: update it to send email and SMS.</p>
{:else if s}
  <div class="card">
    <strong>Email</strong>
    <span class="muted">Your own mailbox (an app password) or any SMTP login.</span>
    <div class="grid">
      <label>Mail server <input bind:value={s.email.host} placeholder="smtp.gmail.com" spellcheck="false" /></label>
      <label
        >Port and security
        <span class="pair">
          <input type="number" min="1" max="65535" bind:value={s.email.port} class="num" aria-label="Port" />
          <select bind:value={s.email.security} aria-label="Security">
            <option value="starttls">STARTTLS (587)</option>
            <option value="tls">TLS (465)</option>
            <option value="none">None</option>
          </select>
        </span></label
      >
      <label>Login <input bind:value={s.email.user} placeholder="you@example.com" spellcheck="false" /></label>
      <label
        >Password <input
          type="password"
          autocomplete="new-password"
          bind:value={typed.smtp_password}
          placeholder={kept("smtp_password") ? "kept (type to change)" : "app password"}
        /></label
      >
      <label>From <input bind:value={s.email.from} placeholder="the login when empty" spellcheck="false" /></label>
      <label>To <input bind:value={s.email.to} placeholder="where it goes, comma-separated" spellcheck="false" /></label
      >
    </div>
    <div class="row">
      <button type="button" class="btn" disabled={busy} onclick={() => void test("email")}
        >Save and send a test email</button
      >
      {#if shown?.emailReady}<span class="ok">Ready</span>{/if}
    </div>
  </div>

  <div class="card">
    <strong>SMS</strong>
    <div class="row">
      <select bind:value={s.sms.kind} aria-label="SMS service">
        <option value="">Off</option>
        <option value="twilio">Twilio</option>
        <option value="http">A gateway's web address (any service)</option>
      </select>
      {#if s.sms.kind}
        <label class="inline"
          >To <input bind:value={s.sms.to} placeholder="your number(s), comma-separated" spellcheck="false" /></label
        >
      {/if}
    </div>
    {#if s.sms.kind === "twilio"}
      <div class="grid">
        <label>Account SID <input bind:value={s.sms.twilioSid} spellcheck="false" /></label>
        <label
          >Auth token <input
            type="password"
            autocomplete="new-password"
            bind:value={typed.twilio_token}
            placeholder={kept("twilio_token") ? "kept (type to change)" : ""}
          /></label
        >
        <label>From number <input bind:value={s.sms.twilioFrom} placeholder="+1…" spellcheck="false" /></label>
      </div>
    {:else if s.sms.kind === "http"}
      <div class="grid">
        <label
          >Address <input
            bind:value={s.sms.url}
            placeholder="https://… (the gateway's API address)"
            spellcheck="false"
          /></label
        >
        <label
          >Sent as <select bind:value={s.sms.method} aria-label="Method">
            <option value="GET">GET (fields in the address)</option>
            <option value="POST">POST (a form)</option>
          </select></label
        >
        <label>Number field <input bind:value={s.sms.numberKey} placeholder="number" spellcheck="false" /></label>
        <label>Message field <input bind:value={s.sms.messageKey} placeholder="message" spellcheck="false" /></label>
      </div>
      <p class="muted">Other fields the gateway wants (api key, sender id, type …). Tick "secret" for keys.</p>
      {#each s.sms.params as p, i (i)}
        <div class="row">
          <input bind:value={p.key} placeholder="field" class="key" spellcheck="false" />
          {#if p.secret}
            <input
              type="password"
              autocomplete="new-password"
              bind:value={typed[`param:${p.key}`]}
              placeholder={kept(`param:${p.key}`) ? "kept (type to change)" : "value"}
            />
          {:else}
            <input bind:value={p.value} placeholder="value" spellcheck="false" />
          {/if}
          <label class="inline"><input type="checkbox" bind:checked={p.secret} /> secret</label>
          <button
            type="button"
            class="icon"
            aria-label="Remove the field"
            title="Remove the field"
            onclick={() => s && s.sms.params.splice(i, 1)}><X size={13} /></button
          >
        </div>
      {/each}
      <button type="button" class="btn" onclick={() => s && s.sms.params.push({ key: "", value: "", secret: false })}
        ><Plus size={13} /> Add a field</button
      >
    {/if}
    {#if s.sms.kind}
      <div class="row">
        <button type="button" class="btn" disabled={busy} onclick={() => void test("sms")}
          >Save and send a test SMS</button
        >
        {#if shown?.smsReady}<span class="ok">Ready</span>{/if}
      </div>
    {/if}
  </div>

  <div class="row">
    <button type="button" class="btn primary" disabled={busy} onclick={() => void save()}>Save</button>
    {#if note}<span class="muted">{note}</span>{/if}
  </div>
  {#if error}<p class="error">{error}</p>{/if}
{/if}

<style>
  h3 {
    margin: var(--qx-space-4) 0 var(--qx-space-1);
    font-size: 13px;
  }

  .muted {
    color: var(--qx-text-secondary);
  }

  .card {
    display: grid;
    gap: 6px;
    margin: var(--qx-space-2) 0;
    padding: var(--qx-space-2) var(--qx-space-3);
    border: 1px solid var(--qx-border);
    border-radius: var(--qx-radius-card);
  }

  .grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(280px, 1fr));
    gap: 6px 12px;
  }

  .pair {
    display: flex;
    gap: 6px;
  }

  .pair select {
    flex: 1;
  }

  .grid {
    align-items: start;
  }

  .grid label {
    display: grid;
    gap: 2px;
    color: var(--qx-text-secondary);
    font-size: var(--qx-text-small);
  }

  .row {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px;
  }

  .inline {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    color: var(--qx-text-secondary);
  }

  input:not([type="checkbox"]),
  select {
    min-width: 0;
    padding: 4px 8px;
    border: 1px solid var(--qx-border);
    border-radius: var(--qx-radius-button);
    background: var(--qx-bg-window);
    color: var(--qx-text);
    font: inherit;
  }

  .row input:not([type="checkbox"]) {
    flex: 1;
  }

  .row input.key {
    flex: 0 1 160px;
  }

  .num {
    width: 80px;
  }

  input:focus,
  select:focus {
    outline: none;
    border-color: var(--qx-accent);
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
    justify-self: start;
  }

  .btn.primary {
    background: var(--qx-accent);
    border-color: var(--qx-accent);
    color: #fff;
  }

  .icon {
    display: grid;
    place-items: center;
    width: 24px;
    height: 24px;
    border: 0;
    background: transparent;
    color: var(--qx-text-muted);
    cursor: pointer;
  }

  .ok {
    color: var(--qx-status-done);
    font-size: var(--qx-text-small);
  }

  .error {
    color: var(--qx-status-failed);
  }
</style>
