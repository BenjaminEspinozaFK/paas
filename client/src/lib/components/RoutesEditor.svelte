<script lang="ts">
	import { t } from '#lib/i18n/index.svelte.ts';
	import type { Route } from '#lib/api/types.ts';

	let {
		routes = $bindable([]),
		targets,
		host,
		disabled = false
	}: {
		routes: Route[];
		/** Apps del proyecto a las que se puede enviar tráfico. */
		targets: string[];
		/** Dominio de la app, para mostrar cómo queda cada ruta. */
		host: string | null;
		disabled?: boolean;
	} = $props();

	function add() {
		routes = [...routes, { path: '/api', app: targets[0] ?? '', stripPrefix: true }];
	}
</script>

<div class="space-y-2">
	{#each routes as route, i (i)}
		<div class="rounded-lg border border-zinc-200 p-3">
			<div class="flex flex-wrap items-center gap-2">
				<input
					class="input w-36 font-mono text-xs"
					placeholder={t('app.routePath')}
					bind:value={route.path}
					{disabled}
					spellcheck="false"
					autocomplete="off"
				/>
				<span class="text-zinc-400">→</span>
				<select class="input w-auto min-w-40 text-xs" bind:value={route.app} {disabled} aria-label={t('app.routeTarget')}>
					{#each targets as target (target)}<option value={target}>{target}</option>{/each}
				</select>
				<label class="ml-1 flex items-center gap-1.5 text-xs text-zinc-600" title={t('app.routeStripHint')}>
					<input type="checkbox" class="accent-brand-600" bind:checked={route.stripPrefix} {disabled} />
					{t('app.routeStrip')}
				</label>
				{#if !disabled}
					<button
						type="button"
						class="btn-ghost ml-auto px-2"
						aria-label={t('common.remove')}
						onclick={() => (routes = routes.filter((_, j) => j !== i))}
					>
						<svg class="size-4" fill="none" viewBox="0 0 24 24" stroke-width="1.8" stroke="currentColor">
							<path stroke-linecap="round" stroke-linejoin="round" d="M6 18 18 6M6 6l12 12" />
						</svg>
					</button>
				{/if}
			</div>
			{#if host && route.path && route.app}
				<p class="mt-2 font-mono text-[11px] text-zinc-500">
					{host}<span class="text-zinc-800">{route.path}</span>/tasks
					→ <span class="text-zinc-800">{route.app}</span>{route.stripPrefix ? '' : route.path}/tasks
				</p>
			{/if}
		</div>
	{:else}
		<p class="text-sm text-zinc-500">{t('app.routesEmpty')}</p>
	{/each}

	{#if !disabled}
		{#if targets.length === 0}
			<p class="hint">{t('app.routesNoTargets')}</p>
		{:else}
			<button type="button" class="btn-secondary" onclick={add}>+ {t('app.routeAdd')}</button>
		{/if}
	{/if}
</div>
