<script lang="ts">
  // A line from the selected comment on its page to its row in the comment
  // list, drawn over both while both ends are in sight. It is laid over the
  // page area and the list together, so it follows their scrolling, sizes
  // and contents by watching them rather than their state.
  import { untrack } from "svelte";
  import type { Box } from "../lib/coords";

  interface Props {
    /** The selected comment, `null` when there is none. */
    commentKey: string | null;
    comment: (key: string) => { comment: Box; pages: Box[]; view: Box } | null;
    row: (key: string) => { x: number; y: number } | null;
  }

  let { commentKey, comment, row }: Props = $props();

  interface Line {
    x1: number;
    y1: number;
    x2: number;
    y2: number;
    /** The pages along the line, where it takes the colour that shows on paper. */
    pages: Box[];
  }

  let svg: SVGSVGElement | undefined = $state();
  let line = $state.raw<Line | null>(null);

  function measure(key: string) {
    const target = svg;
    const to = row(key);
    const from = to && comment(key);
    if (!target || !to || !from) {
      line = null;
      return;
    }
    const { comment: c, view } = from;
    const top = Math.max(c.top, view.top);
    const bottom = Math.min(c.top + c.height, view.top + view.height);
    const right = Math.min(c.left + c.width, view.left + view.width);
    if (top > bottom || right < Math.max(c.left, view.left)) {
      line = null;
      return;
    }
    const origin = target.getBoundingClientRect();
    line = {
      // From the comment's right side, level with the row where the comment reaches that high.
      x1: right - origin.left,
      y1: Math.min(bottom, Math.max(top, to.y)) - origin.top,
      x2: to.x - origin.left,
      y2: to.y - origin.top,
      pages: from.pages.map((p) => ({ ...p, left: p.left - origin.left, top: p.top - origin.top })),
    };
  }

  $effect(() => {
    const key = commentKey;
    const target = svg;
    const area = target?.parentElement;
    if (!key || !target || !area) {
      line = null;
      return;
    }
    untrack(() => measure(key));
    let frame = 0;
    const later = () => {
      if (!frame) frame = requestAnimationFrame(() => {
        frame = 0;
        measure(key);
      });
    };
    // Scrolling, a change of size, and any change to what is shown (the
    // zoom, the list's order, filters and text size) can move either end.
    const resized = new ResizeObserver(later);
    resized.observe(area);
    const changed = new MutationObserver((records) => {
      if (records.some((r) => !target.contains(r.target))) later();
    });
    changed.observe(area, { subtree: true, childList: true, characterData: true, attributes: true });
    area.addEventListener("scroll", later, { capture: true, passive: true });
    return () => {
      cancelAnimationFrame(frame);
      resized.disconnect();
      changed.disconnect();
      area.removeEventListener("scroll", later, { capture: true });
    };
  });

  function offPages(pages: Box[]): string {
    return "M-100000 -100000H100000V100000H-100000Z" + pages.map((p) => `M${p.left} ${p.top}h${p.width}v${p.height}h${-p.width}Z`).join("");
  }
</script>

<svg class="connector" bind:this={svg} aria-hidden="true">
  {#if line}
    <defs>
      <clipPath id="connector-on-pages">
        {#each line.pages as p, i (i)}
          <rect x={p.left} y={p.top} width={p.width} height={p.height} />
        {/each}
      </clipPath>
      <clipPath id="connector-off-pages">
        <path clip-rule="evenodd" d={offPages(line.pages)} />
      </clipPath>
    </defs>
    <line class="off-pages" clip-path="url(#connector-off-pages)" x1={line.x1} y1={line.y1} x2={line.x2} y2={line.y2} />
    <line class="on-pages" clip-path="url(#connector-on-pages)" x1={line.x1} y1={line.y1} x2={line.x2} y2={line.y2} />
  {/if}
</svg>

<style>
  .connector {
    position: absolute;
    inset: 0;
    z-index: 2;
    width: 100%;
    height: 100%;
    pointer-events: none;
  }

  line {
    stroke-width: 1;
  }

  .on-pages {
    stroke: var(--accent-paper);
  }

  .off-pages {
    stroke: var(--accent);
  }
</style>
