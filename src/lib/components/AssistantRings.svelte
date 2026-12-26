<script lang="ts">
  /**
   * The thin HUD rings round Jagnar's face, shared by the stage and the floating head. They are square on the shorter
   * side of the nearest box that measures itself (container-type: size), centred in it. They stand still while Jagnar
   * rests and turn while it listens, talks or works. `strong` (the floating head, over any desktop) draws them brighter on a dark
   * disc so they read on light backgrounds too.
   */
  let { busy = false, strong = false }: { busy?: boolean; strong?: boolean } = $props();
</script>

<div class="rings" class:busy class:strong aria-hidden="true">
  <svg viewBox="0 0 100 100">
    <circle class="r0" cx="50" cy="50" r="49" />
    <circle class="ticks" cx="50" cy="50" r="47" />
  </svg>
  <svg class="spin a" viewBox="0 0 100 100"><circle class="arc" cx="50" cy="50" r="44.5" /></svg>
  <svg class="spin b" viewBox="0 0 100 100"><circle class="arc2" cx="50" cy="50" r="41.5" /></svg>
  <svg class="spin c" viewBox="0 0 100 100">
    <circle class="dot-c" cx="50" cy="1" r="0.7" />
    <circle class="dot-c" cx="50" cy="99" r="0.7" />
  </svg>
</div>

<style>
  .rings {
    position: absolute;
    top: 50%;
    left: 50%;
    width: min(100cqw, 100cqh);
    height: min(100cqw, 100cqh);
    transform: translate(-50%, -50%);
    pointer-events: none;
  }

  .rings svg {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    fill: none;
    overflow: visible;
  }

  .r0 {
    stroke: rgba(95, 212, 255, 0.14);
    stroke-width: 0.15;
  }

  .ticks {
    stroke: rgba(240, 168, 64, 0.35);
    stroke-width: 0.9;
    stroke-dasharray: 0.12 1.83;
  }

  .arc {
    stroke: rgba(240, 168, 64, 0.55);
    stroke-width: 0.35;
    stroke-dasharray: 38 12 6 12 18 54;
    stroke-linecap: round;
  }

  .arc2 {
    stroke: rgba(95, 212, 255, 0.35);
    stroke-width: 0.25;
    stroke-dasharray: 20 40 50 20;
  }

  .dot-c {
    fill: #5fd4ff;
    opacity: 0.8;
  }

  /* The floating head: a dark disc inside the outer ring, the lines brighter and thicker (owner 2026-12-22). */
  .strong {
    border-radius: 50%;
    background: radial-gradient(circle, rgba(3, 6, 8, 0.6) 0 66%, rgba(3, 6, 8, 0.35) 70%, transparent 71%);
  }

  .strong .r0 {
    stroke: rgba(95, 212, 255, 0.55);
    stroke-width: 0.6;
  }

  .strong .ticks {
    stroke: rgba(240, 168, 64, 0.7);
    stroke-width: 1.4;
  }

  .strong .arc {
    stroke: rgba(240, 168, 64, 0.95);
    stroke-width: 1;
  }

  .strong .arc2 {
    stroke: rgba(95, 212, 255, 0.7);
    stroke-width: 0.7;
  }

  .strong .dot-c {
    opacity: 1;
  }

  /* Each turning ring is its own layer, turned whole by the graphics card: smooth at every speed and lighter than
     redrawing the picture (Windows test 2026-12-21: 12.7 % of one core against 15.7 % in steps, 15.8 % redrawn). */
  .spin {
    will-change: transform;
    animation: turn 60s linear infinite;
  }

  .spin.b {
    animation-duration: 90s;
    animation-direction: reverse;
  }

  .spin.c {
    animation-duration: 40s;
  }

  /* Idle, the rings stand still where they are and turn on from there when Jagnar listens, talks or works (owner
     2026-12-27: Windows measured 8.5 % with the window open; the always-turning rings kept the desktop compositor and
     the remote-desktop app redrawing and sending the screen). */
  .rings:not(.busy) .spin {
    animation-play-state: paused;
  }

  .busy .spin {
    animation-duration: 9s;
  }

  .busy .spin.b {
    animation-duration: 14s;
  }

  .busy .arc {
    stroke: rgba(240, 168, 64, 0.85);
  }

  .strong.busy .arc {
    stroke: #f0a840;
  }

  @keyframes turn {
    to {
      transform: rotate(360deg);
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .spin {
      animation: none;
    }
  }
</style>
