<script lang="ts">
  let { width, letter = true }: { width: number; letter?: boolean } = $props();
</script>

<svg class="pigeon" aria-hidden="true" {width} height={(width * 150) / 210} viewBox="0 0 210 150">
  <path class="line foot" d="M98 122v22m-7 0h15M116 120v24m-7 0h15" stroke-width="4" />
  <path class="body" d="M8 112C52 98 74 62 110 50c4-22 24-34 42-28 15 5 20 18 17 32 1 42-29 72-70 72-31 0-60-2-91-14z" />
  <path class="neck" d="M110 50c4-22 24-34 42-28 15 5 20 18 17 32 0 12-3 22-8 32-16 4-40-6-51-36z" />
  <path class="body" d="M112 46c5-19 23-29 40-24 15 5 20 18 17 32-14 6-42 6-57-8z" />
  <path class="wing" d="M36 106c22-34 58-46 92-32-2 30-40 46-92 32z" />
  <path class="line feather" d="M60 104c16-14 36-20 56-18M54 97c14-14 34-22 58-20" stroke-width="3.5" />
  <path class="beak" d="M168 39 185 46 168 51z" />
  <circle cx="153" cy="39" r="5" fill="#fff" />
  <circle cx="154" cy="39" r="2.4" fill="#101820" />
  {#if letter}
    <path class="line foot" d="M181 47v9" stroke-width="2" />
    <rect class="letter" x="164" y="56" width="36" height="25" rx="3" fill="#fff" />
    <path d="m165 58 17 13 17-13" fill="none" stroke="#c8391f" stroke-width="2.5" stroke-linejoin="round" />
  {/if}
</svg>

<style>
  .pigeon { display: block; flex: none; }
  .body { fill: var(--pigeon-body); }
  .neck { fill: var(--pigeon-neck); }
  .wing { fill: var(--pigeon-wing); }
  .letter { stroke: var(--pigeon-body); stroke-width: 1.5; }
  .beak { fill: var(--pigeon-foot); }
  .line { fill: none; stroke-linecap: round; }
  .foot { stroke: var(--pigeon-foot); }
  .feather { stroke: var(--pigeon-body); }
</style>
