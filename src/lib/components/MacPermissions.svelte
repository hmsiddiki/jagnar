<script lang="ts">
  /**
   * Settings, Mac permissions (owner 2026-12-05: what to do must be described step by step, so a user understands
   * it). Jagnar's master needs two macOS allows to work on the screen: Screen Recording (to see windows) and
   * Accessibility (to use the mouse and keys). macOS keeps them per program and may forget them after an update. This
   * page shows their state on the shown Mac, opens the right macOS page, shows the program to add in Finder, and
   * restarts Jagnar's background part so a new allow takes effect.
   */
  import { callOn, shownMachine, shownPlace } from "$lib/remote";
  import { settings } from "$lib/stores/settings.svelte";
  import { errorText } from "$lib/api";

  type Status = {
    mac: boolean;
    screenRecording?: boolean;
    accessibility?: boolean;
    /** The voice's microphone: allowed, denied, restricted, not_asked or unknown. */
    microphone?: string;
    program?: string;
    name?: string;
    folder?: string;
  };

  const place = $derived((void settings.machine, shownPlace()));
  let st = $state<Status | null>(null);
  let error = $state("");
  let note = $state("");
  let busy = $state(false);

  function call<T>(cmd: string, args: Record<string, unknown> = {}): Promise<T> {
    return callOn<T>(shownMachine(), cmd, args);
  }

  async function load(): Promise<void> {
    const asked = shownMachine();
    try {
      const s = await call<Status>("mac_permissions");
      if (shownMachine() !== asked) return;
      st = s;
      error = "";
    } catch (e) {
      if (shownMachine() === asked) error = errorText(e);
    }
  }

  $effect(() => {
    void settings.machine;
    void load();
  });

  async function act(fn: () => Promise<unknown>, done = ""): Promise<void> {
    busy = true;
    error = "";
    try {
      await fn();
      note = done;
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = false;
    }
  }

  const name = $derived(st?.name || "Jagnar Master");
  const allOn = $derived(!!st?.screenRecording && !!st?.accessibility);

  // A new allow takes effect when the program starts again: the background part is restarted, unless agents work.
  async function restart(): Promise<void> {
    await act(async () => {
      const working = await call<number>("agents_working").catch(() => 0);
      if (working > 0)
        throw new Error(
          `${working} agent${working > 1 ? "s are" : " is"} working on ${place}: restart when ${working > 1 ? "they finish" : "it finishes"}.`,
        );
      await call("master_restart").catch(() => {});
      // The master is back within seconds; then the allows are read again.
      for (let i = 0; i < 15; i++) {
        await new Promise((r) => setTimeout(r, 1000));
        try {
          st = await call<Status>("mac_permissions");
          break;
        } catch {
          // Not back yet.
        }
      }
    }, "Jagnar's background part started again and read the permissions anew.");
  }

  const MIC: Record<string, string> = {
    allowed: "on",
    denied: "turned off",
    restricted: "blocked",
    not_asked: "not asked yet",
  };
  const micOn = $derived(st?.microphone === "allowed");
  const micOff = $derived(st?.microphone === "denied" || st?.microphone === "restricted");

  const PAGES = [
    {
      key: "screenRecording" as const,
      page: "screen",
      title: "Screen Recording",
      macName: "Screen & System Audio Recording",
      why: "to see the windows on the screen and read their titles. Without it, Jagnar sees only the desktop picture.",
    },
    {
      key: "accessibility" as const,
      page: "accessibility",
      title: "Accessibility",
      macName: "Accessibility",
      why: "to use the mouse, the keys and the windows, and to read the buttons and fields in them.",
    },
  ];
</script>

<h2>Mac permissions</h2>
<p class="intro">
  To work on the screen of {place} (jobs, lessons, tasks on the screen), macOS must allow Jagnar two things. macOS asks once
  per program, and after an update it may see the new version as a new program and forget them: check here then.
</p>

{#if error}<p class="error" role="alert">{error}</p>{/if}

{#if st && !st.mac}
  <p class="muted">{place} is not a Mac: there is nothing to allow here.</p>
{:else if st}
  <div class="status" class:good={allOn}>
    {#if allOn}
      Both permissions are on: Jagnar can see and use the screen of {place}.
    {:else}
      Something is missing below: follow its steps, then press "Check again".
    {/if}
  </div>

  {#each PAGES as p (p.key)}
    <section class="perm">
      <h3>
        <span class="mark" class:on={st[p.key]}>{st[p.key] ? "✓" : "✗"}</span>
        {p.title}
        <span class="muted small">{st[p.key] ? "on" : "missing"}</span>
      </h3>
      <p class="muted">{name} needs it {p.why}</p>
      {#if !st[p.key]}
        <ol>
          <li>
            Press <strong>Open the macOS page</strong> below (or: Apple menu, System Settings, Privacy & Security, {p.macName}).
          </li>
          <li>
            Is <strong>{name}</strong> in the list? Turn its switch on. If it is already on, turn it off and on again (after
            an update macOS needs that).
          </li>
          <li>
            Not in the list? Press <strong>Show {name} in Finder</strong> below and drag it from the Finder window into
            the list. Or press <strong>+</strong> under the list, press <kbd>Cmd</kbd>+<kbd>Shift</kbd>+<kbd>G</kbd>,
            paste <code>{st.folder || "/Applications/Jagnar.app/Contents/Helpers"}</code>, press Return, choose
            <strong>{name}</strong> and press Open. (Right-click, Show Package Contents works only in Finder, not in that
            box.)
          </li>
          <li>
            If macOS offers <strong>Quit & Reopen</strong>, press it or Later. Then press <strong>Check again</strong> here.
          </li>
        </ol>
        <div class="bar">
          <button
            type="button"
            class="btn primary"
            disabled={busy}
            onclick={() =>
              void act(
                () => call("mac_permissions_open", { which: p.page }),
                `The ${p.macName} page is open on ${place}.`,
              )}>Open the macOS page</button
          >
          <button
            type="button"
            class="btn"
            disabled={busy}
            onclick={() => void act(() => call("mac_permissions_reveal"), `${name} is shown in Finder on ${place}.`)}
            >Show {name} in Finder</button
          >
        </div>
      {/if}
    </section>
  {/each}

  {#if st.microphone && st.microphone !== "unknown"}
    <section class="perm">
      <h3>
        <span class="mark" class:on={micOn} class:wait={!micOn && !micOff}>{micOn ? "✓" : micOff ? "✗" : "–"}</span>
        Microphone
        <span class="muted small">{MIC[st.microphone] ?? st.microphone}, only the voice needs it</span>
      </h3>
      <p class="muted">
        Jagnar needs it to hear its name and what you say, when the voice is on (Settings, Voice). The screen jobs above
        work without it.
      </p>
      {#if st.microphone === "not_asked"}
        <p class="muted">
          Nothing to do now: the first time the voice listens, macOS asks whether <strong>Jagnar</strong> may use the
          microphone. Press <strong>Allow</strong>.
        </p>
      {:else if st.microphone === "denied"}
        <ol>
          <li>
            Press <strong>Open the macOS page</strong> below (or: Apple menu, System Settings, Privacy & Security,
            Microphone).
          </li>
          <li>
            Turn on the switch next to <strong>Jagnar</strong> (and <strong>{name}</strong> if it is listed too: that is
            Jagnar's background part, which listens while no window is open).
          </li>
          <li>Turn the voice off and on again in Settings, Voice, then press <strong>Check again</strong> here.</li>
        </ol>
        <div class="bar">
          <button
            type="button"
            class="btn primary"
            disabled={busy}
            onclick={() =>
              void act(
                () => call("mac_permissions_open", { which: "microphone" }),
                `The Microphone page is open on ${place}.`,
              )}>Open the macOS page</button
          >
        </div>
      {:else if st.microphone === "restricted"}
        <p class="muted">
          A profile installed on this Mac (by a school or company) or Screen Time blocks the microphone. Whoever manages
          the Mac can lift it; Jagnar cannot.
        </p>
      {/if}
    </section>
  {/if}

  <div class="bar">
    <button type="button" class="btn" disabled={busy} onclick={() => void act(load, "Checked.")}>Check again</button>
    {#if !allOn}
      <button type="button" class="btn" disabled={busy} onclick={() => void restart()}
        >Turned it on, still missing? Restart Jagnar's background part</button
      >
    {/if}
  </div>
  <p class="muted small">
    Screen Recording often only takes effect once the program starts again: the restart button does that (running agents
    stop, so it waits while any work).
  </p>
  {#if note}<p class="muted small">{note}</p>{/if}
  {#if st.program}<p class="muted small">The program: <code>{st.program}</code></p>{/if}
{:else if !error}
  <p class="muted">Looking…</p>
{/if}

<style>
  .intro,
  .muted {
    color: var(--qx-text-secondary);
  }
  .small {
    font-size: 0.9em;
  }
  .error {
    color: var(--qx-error, #e5484d);
  }
  .status {
    padding: 8px 12px;
    border-radius: 6px;
    border: 1px solid var(--qx-border);
    margin: 8px 0 12px;
  }
  .status.good {
    border-color: color-mix(in srgb, #30a46c 60%, transparent);
  }
  .perm {
    border: 1px solid var(--qx-border);
    border-radius: 8px;
    padding: 10px 14px;
    margin-bottom: 12px;
  }
  .perm h3 {
    display: flex;
    gap: 8px;
    align-items: baseline;
    margin: 0 0 4px;
    font-size: 1em;
  }
  .mark {
    color: var(--qx-error, #e5484d);
    font-weight: 700;
  }
  .mark.on {
    color: #30a46c;
  }
  .mark.wait {
    color: var(--qx-text-secondary);
  }
  ol {
    margin: 6px 0 8px;
    padding-left: 20px;
    line-height: 1.6;
  }
  .bar {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    margin: 6px 0;
  }
  code {
    user-select: all;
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
</style>
