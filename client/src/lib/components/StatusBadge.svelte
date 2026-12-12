<script lang="ts">
	import { t } from '#lib/i18n/index.svelte.ts';
	import type { Phase } from '#lib/api/types.ts';

	let { phase, size = 'sm' }: { phase: Phase; size?: 'sm' | 'md' } = $props();

	const styles: Record<Phase, { badge: string; dot: string; pulse: boolean }> = {
		Running: { badge: 'bg-emerald-50 text-emerald-700 ring-emerald-600/20', dot: 'bg-emerald-500', pulse: false },
		Deploying: { badge: 'bg-amber-50 text-amber-700 ring-amber-600/20', dot: 'bg-amber-500', pulse: true },
		Pending: { badge: 'bg-sky-50 text-sky-700 ring-sky-600/20', dot: 'bg-sky-500', pulse: true },
		Building: { badge: 'bg-violet-50 text-violet-700 ring-violet-600/20', dot: 'bg-violet-500', pulse: true },
		Stopped: { badge: 'bg-zinc-100 text-zinc-600 ring-zinc-500/20', dot: 'bg-zinc-400', pulse: false },
		Failed: { badge: 'bg-red-50 text-red-700 ring-red-600/20', dot: 'bg-red-500', pulse: false },
		Suspended: { badge: 'bg-orange-50 text-orange-700 ring-orange-600/20', dot: 'bg-orange-500', pulse: false },
		Sleeping: { badge: 'bg-indigo-50 text-indigo-700 ring-indigo-600/20', dot: 'bg-indigo-400', pulse: false }
	};
	const s = $derived(styles[phase]);
</script>

<span
	class="inline-flex items-center gap-1.5 rounded-full font-medium whitespace-nowrap ring-1 ring-inset {s.badge}
		{size === 'md' ? 'px-3 py-1 text-sm' : 'px-2 py-0.5 text-xs'}"
>
	<span class="relative flex size-2">
		{#if s.pulse}
			<span class="absolute inline-flex size-full animate-ping rounded-full opacity-75 {s.dot}"></span>
		{/if}
		<span class="relative inline-flex size-2 rounded-full {s.dot}"></span>
	</span>
	{t(`phase.${phase}` as const)}
</span>
