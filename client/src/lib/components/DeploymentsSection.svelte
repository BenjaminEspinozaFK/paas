<script lang="ts">
	import { tick } from 'svelte';
	import { api } from '#lib/api/client.ts';
	import type { AppView, BuildPhase, BuildView } from '#lib/api/types.ts';
	import Modal from '#lib/components/Modal.svelte';
	import { i18n, t } from '#lib/i18n/index.svelte.ts';
	import { BuildLogStream } from '#lib/stores/live.svelte.ts';

	let {
		app,
		builds,
		appPath,
		canEdit
	}: {
		app: AppView;
		/** Builds de esta app, del más nuevo al más antiguo. */
		builds: BuildView[];
		appPath: string;
		canEdit: boolean;
	} = $props();

	const phaseStyle: Record<BuildPhase, string> = {
		Pending: 'bg-zinc-100 text-zinc-600 ring-zinc-500/20',
		Running: 'bg-violet-50 text-violet-700 ring-violet-600/20',
		Succeeded: 'bg-emerald-50 text-emerald-700 ring-emerald-600/20',
		Failed: 'bg-red-50 text-red-700 ring-red-600/20'
	};

	const short = (commit: string) => commit.slice(0, 7);
	const commitUrl = (b: BuildView) =>
		b.repo.startsWith('https://github.com/') ? `${b.repo}/commit/${b.commit}` : null;
	const seconds = (b: BuildView) =>
		b.startedAt && b.finishedAt ? Math.round((Date.parse(b.finishedAt) - Date.parse(b.startedAt)) / 1000) : null;
	/** El build cuya imagen está corriendo ahora. */
	const isLive = (b: BuildView) => app.image.endsWith(`:${b.name}`);

	// ---- Desplegar ahora ----
	let deploying = $state(false);
	let deployError = $state<string | null>(null);
	async function deploy() {
		deploying = true;
		deployError = null;
		try {
			const build = await api.post<BuildView>(`${appPath}/deploy`);
			openLogs(build);
		} catch (err) {
			deployError = i18n.error(err);
		} finally {
			deploying = false;
		}
	}

	// ---- Logs del build ----
	let viewing = $state<BuildView | null>(null);
	let showLogs = $state(false);
	const logs = new BuildLogStream();
	let logBox = $state<HTMLDivElement>();

	function openLogs(build: BuildView) {
		viewing = build;
		showLogs = true;
		logs.start(`${appPath}/builds/${build.name}/logs`);
	}
	$effect(() => {
		if (!showLogs) logs.stop();
	});
	$effect(() => {
		if (logs.lines.length) tick().then(() => logBox?.scrollTo({ top: logBox.scrollHeight }));
	});
	// El build abierto, actualizado en vivo (fase, error).
	const current = $derived(builds.find((b) => b.name === viewing?.name) ?? viewing);
</script>

<section id="deployments" class="card mb-6 scroll-mt-20">
	<div class="flex flex-wrap items-center justify-between gap-3 border-b border-zinc-100 px-5 py-4">
		<div class="min-w-0">
			<h2 class="font-semibold">{t('build.title')}</h2>
			{#if app.source}
				<p class="mt-0.5 truncate font-mono text-xs text-zinc-500">
					{app.source.repo.replace('https://', '')} · {app.source.branch}{app.source.context !== '.' ? ` · /${app.source.context}` : ''}
					<span class="ml-2 rounded-full bg-zinc-100 px-2 py-0.5 font-sans text-[11px] text-zinc-600">
						{app.source.autoDeploy ? t('build.autoDeployOn') : t('build.autoDeployOff')}
					</span>
				</p>
			{/if}
		</div>
		{#if canEdit}
			<button class="btn-primary" onclick={deploy} disabled={deploying}>
				{deploying ? t('build.deploying') : t('build.deploy')}
			</button>
		{/if}
	</div>
	{#if deployError}<p class="mx-5 mt-3 alert-error">{deployError}</p>{/if}

	{#if builds.length === 0}
		<p class="px-5 py-4 text-sm text-zinc-500">{t('build.empty')}</p>
	{:else}
		<ul class="divide-y divide-zinc-100">
			{#each builds as build (build.name)}
				{@const url = commitUrl(build)}
				{@const took = seconds(build)}
				<li>
					<button class="flex w-full items-center gap-4 px-5 py-3 text-left hover:bg-zinc-50" onclick={() => openLogs(build)}>
						<span class="inline-flex w-28 shrink-0 items-center justify-center rounded-full px-2 py-0.5 text-xs font-medium ring-1 ring-inset {phaseStyle[build.phase]}">
							{#if build.phase === 'Running'}<span class="mr-1.5 size-1.5 animate-pulse rounded-full bg-violet-500"></span>{/if}
							{t(`build.phase.${build.phase}` as const)}
						</span>
						<span class="min-w-0 flex-1">
							<span class="block truncate text-sm text-zinc-800">{build.message ?? short(build.commit)}</span>
							<span class="block truncate text-xs text-zinc-500">
								{#if url}
									<a class="font-mono hover:underline" href={url} target="_blank" rel="noopener noreferrer" onclick={(e) => e.stopPropagation()}>{short(build.commit)}</a>
								{:else}
									<span class="font-mono">{short(build.commit)}</span>
								{/if}
								{#if build.author}· {build.author}{/if}
								· {t(`build.trigger.${build.trigger}` as const)}
								· {i18n.ago(build.createdAt)}
								{#if took !== null}· {t('build.took', { seconds: took })}{/if}
							</span>
						</span>
						{#if isLive(build)}
							<span class="rounded-full bg-emerald-50 px-2 py-0.5 text-[11px] font-medium text-emerald-700 ring-1 ring-emerald-600/20 ring-inset">{t('build.current')}</span>
						{/if}
						<svg class="size-4 text-zinc-300" viewBox="0 0 20 20" fill="currentColor">
							<path d="M7.05 4.05a.75.75 0 0 1 1.06 0l5.25 5.25a1 1 0 0 1 0 1.4l-5.25 5.25a.75.75 0 1 1-1.06-1.06L11.94 10 7.05 5.11a.75.75 0 0 1 0-1.06Z" />
						</svg>
					</button>
				</li>
			{/each}
		</ul>
	{/if}
</section>

<Modal bind:open={showLogs} wide title="{t('build.logs')} · {current ? short(current.commit) : ''}" description={current?.message ?? undefined}>
	{#if current}
		<div class="mb-3 flex items-center gap-2 text-xs">
			<span class="inline-flex items-center rounded-full px-2 py-0.5 font-medium ring-1 ring-inset {phaseStyle[current.phase]}">
				{t(`build.phase.${current.phase}` as const)}
			</span>
			{#if current.error}<span class="text-red-600">{current.error}</span>{/if}
		</div>
	{/if}
	<div bind:this={logBox} class="keep-dark h-96 overflow-auto rounded-lg bg-zinc-950 p-3 font-mono text-[11px] leading-relaxed text-zinc-300">
		{#each logs.lines as line, i (i)}
			<div class="whitespace-pre-wrap break-all {/error|failed/i.test(line) ? 'text-red-400' : ''}">{line}</div>
		{:else}
			<div class="text-zinc-500">{logs.unavailable ? t('build.logsUnavailable') : t('app.logsWaiting')}</div>
		{/each}
	</div>
</Modal>
