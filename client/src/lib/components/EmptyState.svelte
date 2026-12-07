<script lang="ts">
	import type { Snippet } from 'svelte';

	let {
		title,
		hint,
		icon,
		action
	}: { title: string; hint?: string; icon?: Snippet; action?: Snippet } = $props();
</script>

<div class="card flex flex-col items-center border-dashed px-6 py-14 text-center">
	<div class="mb-4 flex size-12 items-center justify-center rounded-xl bg-brand-50 text-brand-600">
		{#if icon}
			{@render icon()}
		{:else}
			<svg class="size-6" fill="none" viewBox="0 0 24 24" stroke-width="1.6" stroke="currentColor">
				<path stroke-linecap="round" stroke-linejoin="round" d="M12 4.5v15m7.5-7.5h-15" />
			</svg>
		{/if}
	</div>
	<h3 class="font-semibold text-zinc-900">{title}</h3>
	{#if hint}
		<p class="mt-1 max-w-sm text-sm text-zinc-500">{hint}</p>
	{/if}
	{#if action}
		<div class="mt-5">{@render action()}</div>
	{/if}
</div>
