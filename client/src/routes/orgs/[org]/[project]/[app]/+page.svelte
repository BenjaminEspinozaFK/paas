<script lang="ts">
	import { goto } from '$app/navigation';
	import { page } from '$app/state';
	import { tick } from 'svelte';
	import { api, projectPath } from '#lib/api/client.ts';
	import DeploymentsSection from '#lib/components/DeploymentsSection.svelte';
	import EnvEditor from '#lib/components/EnvEditor.svelte';
	import SourceFields from '#lib/components/SourceFields.svelte';
	import RoutesEditor from '#lib/components/RoutesEditor.svelte';
	import Modal from '#lib/components/Modal.svelte';
	import StatusBadge from '#lib/components/StatusBadge.svelte';
	import { i18n, t } from '#lib/i18n/index.svelte.ts';
	import { LogStream, ProjectLive } from '#lib/stores/live.svelte.ts';
	import { can, DATABASE_ENV_KEYS, type AppView, type EnvVar, type GitSource, type Org, type Route } from '#lib/api/types.ts';

	const orgSlug = $derived(page.params.org as string);
	const projectSlug = $derived(page.params.project as string);
	const appName = $derived(page.params.app as string);
	const base = $derived(projectPath(orgSlug, projectSlug));
	const appPath = $derived(`${base}/apps/${appName}`);

	let org = $state<Org | null>(null);
	let live = $state<ProjectLive | null>(null);
	let logs = $state<LogStream | null>(null);

	$effect(() => {
		api.get<Org>(`/orgs/${orgSlug}`).then((o) => (org = o));
		const stream = new ProjectLive(base);
		const logStream = new LogStream(appPath);
		stream.start();
		logStream.start();
		live = stream;
		logs = logStream;
		return () => {
			stream.stop();
			logStream.stop();
		};
	});

	const app = $derived(live?.apps.find((a) => a.name === appName) ?? null);
	const canEdit = $derived(can(org?.role, 'developer'));
	/** Un proyecto vencido se puede ver y borrar, pero no cambiar. */
	const canChange = $derived(canEdit && app?.phase !== 'Suspended');

	// ---- Formulario de configuración (no se pisa con las actualizaciones en vivo) ----
	let image = $state('');
	let port = $state(0);
	let env = $state<EnvVar[]>([]);
	let database = $state('');
	let routes = $state<Route[]>([]);
	let autoSleep = $state(false);
	/** Repositorio, si la app se construye desde Git. */
	let source = $state<GitSource | null>(null);
	/** Variables secretas que ya tienen valor guardado (el campo vacío = no cambiar). */
	let savedSecrets = $state(new Set<string>());
	let snapshot = $state('');
	let formLoadedFor = $state<string | null>(null);
	let saving = $state(false);
	let saved = $state(false);
	let formError = $state<string | null>(null);

	const formState = () =>
		JSON.stringify({
			image,
			port,
			env: env.map((v) => ({ name: v.name, value: v.value, secret: !!v.secret })),
			database,
			routes: routes.map((r) => ({ path: r.path, app: r.app, stripPrefix: !!r.stripPrefix })),
			autoSleep,
			source
		});

	function resetForm(a: AppView) {
		image = a.image;
		port = a.port;
		// Los valores secretos nunca llegan al navegador: el campo queda vacío.
		env = a.env.map((v) => (v.secret ? { ...v, value: '' } : { ...v }));
		savedSecrets = new Set(a.env.filter((v) => v.secret).map((v) => v.name));
		database = a.database ?? '';
		routes = a.routes.map((r) => ({ ...r, stripPrefix: !!r.stripPrefix }));
		autoSleep = a.autoSleep;
		source = a.source ? { ...a.source } : null;
		snapshot = formState();
		formLoadedFor = a.name;
	}

	$effect(() => {
		if (app && formLoadedFor !== app.name) resetForm(app);
	});

	const dirty = $derived(!!app && formState() !== snapshot);
	/** Apps del proyecto a las que esta puede enviar rutas. */
	const routeTargets = $derived((live?.apps ?? []).map((a) => a.name).filter((n) => n !== appName));
	const host = $derived(app?.url?.replace(/^https?:\/\//, '') ?? null);
	/** Builds de esta app, en vivo. */
	const appBuilds = $derived((live?.builds ?? []).filter((b) => b.app === appName));

	async function save(e: SubmitEvent) {
		e.preventDefault();
		saving = true;
		formError = null;
		try {
			const updated = await api.patch<AppView>(appPath, {
				...(source ? { source } : { image }),
				port,
				env: env.filter((v) => v.name.trim()),
				database: database || null,
				routes: routes.filter((r) => r.path.trim() && r.app),
				autoSleep
			});
			live?.upsert(updated);
			resetForm(updated);
			saved = true;
			setTimeout(() => (saved = false), 2500);
		} catch (err) {
			formError = i18n.error(err);
		} finally {
			saving = false;
		}
	}

	// ---- Escalado ----
	let scaleError = $state<string | null>(null);

	// ---- Despertar (apps dormidas por falta de visitas) ----
	let waking = $state(false);
	let wakeError = $state<string | null>(null);
	async function wake() {
		waking = true;
		wakeError = null;
		try {
			live?.upsert(await api.post<AppView>(`${appPath}/wake`));
		} catch (err) {
			wakeError = i18n.error(err);
		} finally {
			waking = false;
		}
	}
	async function scale(replicas: number) {
		scaleError = null;
		try {
			live?.upsert(await api.patch<AppView>(appPath, { replicas }));
		} catch (err) {
			scaleError = i18n.error(err);
		}
	}

	// ---- Reinicio ----
	let restarting = $state(false);
	async function restart() {
		scaleError = null;
		restarting = true;
		try {
			live?.upsert(await api.post<AppView>(`${appPath}/restart`));
		} catch (err) {
			scaleError = i18n.error(err);
		} finally {
			// La UI se actualiza en vivo; esto solo evita doble clic.
			setTimeout(() => (restarting = false), 3000);
		}
	}

	// Lleva al campo que hay que corregir (acciones del diagnóstico).
	function focusField(id: string) {
		const el = document.getElementById(id);
		el?.scrollIntoView({ behavior: 'smooth', block: 'center' });
		el?.focus({ preventScroll: true });
	}

	// ---- Logs ----
	let follow = $state(true);
	let logBox = $state<HTMLDivElement>();
	$effect(() => {
		// Al llegar líneas nuevas, bajamos al final si "Seguir" está activo.
		if (logs?.lines.length && follow) tick().then(() => logBox?.scrollTo({ top: logBox.scrollHeight }));
	});
	const podColors = ['text-sky-400', 'text-violet-400', 'text-amber-400', 'text-emerald-400', 'text-pink-400'];
	const podNames = $derived([...new Set(logs?.lines.map((l) => l.pod) ?? [])]);
	const podColor = (pod: string) => podColors[podNames.indexOf(pod) % podColors.length];
	const shortPod = (pod: string) => pod.split('-').pop();
	const markerStyle = {
		started: { icon: '▲', color: 'text-emerald-400/80', text: 'app.logsPodStarted' },
		ended: { icon: '▼', color: 'text-zinc-500', text: 'app.logsPodEnded' },
		previous: { icon: '✕', color: 'text-red-400/90', text: 'app.logsPodPrevious' }
	} as const;

	// ---- Eliminar ----
	let deleting = $state(false);
	let confirmText = $state('');
	let deleteError = $state<string | null>(null);
	async function deleteApp() {
		deleteError = null;
		try {
			await api.del(appPath);
			await goto(`/orgs/${orgSlug}/${projectSlug}`);
		} catch (err) {
			deleteError = i18n.error(err);
		}
	}
</script>

{#if !live?.loaded}
	<div class="h-40 animate-pulse rounded-xl bg-zinc-100"></div>
{:else if !app}
	<div class="card p-8 text-center">
		<p class="text-zinc-600">{t('app.notFound')}</p>
		<a class="btn-secondary mt-4" href="/orgs/{orgSlug}/{projectSlug}">{t('common.back')}</a>
	</div>
{:else}
	<!-- Encabezado -->
	<div class="mb-6 flex flex-wrap items-start justify-between gap-4">
		<div class="min-w-0">
			<div class="flex items-center gap-3">
				<h1 class="truncate text-2xl font-semibold tracking-tight">{app.name}</h1>
				<StatusBadge phase={app.phase} size="md" />
			</div>
			<p class="mt-1 truncate font-mono text-sm text-zinc-500">
				{#if app.source}
					⎇ {app.source.repo.replace('https://', '')} · {app.source.branch}{app.latestBuild ? ` @ ${app.latestBuild.commit.slice(0, 7)}` : ''}
				{:else}
					{app.image}
				{/if}
			</p>
		</div>
		{#if app.url && app.phase !== 'Stopped' && app.phase !== 'Suspended'}
			<a class="btn-primary" href={app.url} target="_blank" rel="noopener noreferrer">
				{t('app.open')}
				<svg class="size-4" fill="none" viewBox="0 0 24 24" stroke-width="2" stroke="currentColor">
					<path stroke-linecap="round" stroke-linejoin="round" d="M13.5 6H5.25A2.25 2.25 0 0 0 3 8.25v10.5A2.25 2.25 0 0 0 5.25 21h10.5A2.25 2.25 0 0 0 18 18.75V10.5m-10.5 6L21 3m0 0h-5.25M21 3v5.25" />
				</svg>
			</a>
		{/if}
	</div>

	<!-- Diagnóstico y avisos de estado -->
	{#if app.issue}
		<div class="mb-6 overflow-hidden rounded-xl border border-red-200 bg-red-50/60">
			<div class="flex gap-3 px-5 py-4">
				<svg class="mt-0.5 size-5 shrink-0 text-red-600" fill="none" viewBox="0 0 24 24" stroke-width="1.8" stroke="currentColor">
					<path stroke-linecap="round" stroke-linejoin="round" d="M12 9v3.75m-9.303 3.376c-.866 1.5.217 3.374 1.948 3.374h14.71c1.73 0 2.813-1.874 1.948-3.374L13.949 3.378c-.866-1.5-3.032-1.5-3.898 0L2.697 16.126ZM12 15.75h.007v.008H12v-.008Z" />
				</svg>
				<div class="min-w-0 flex-1">
					<h2 class="font-semibold text-red-800">{t(`issue.${app.issue}` as const, { port: app.port })}</h2>
					<p class="mt-1 text-sm text-red-700/90">{t(`issue.${app.issue}.hint` as const)}</p>
					<div class="mt-3 flex flex-wrap gap-2">
						{#if canChange && app.issue === 'PortNotListening'}
							<button class="btn-secondary py-1.5" onclick={() => focusField('port')}>{t('app.fixPort')}</button>
						{:else if canChange && app.issue === 'ImagePullFailed'}
							<button class="btn-secondary py-1.5" onclick={() => focusField('image')}>{t('app.fixImage')}</button>
						{/if}
						{#if app.issue === 'BuildFailed'}
							<button class="btn-secondary py-1.5" onclick={() => document.getElementById('deployments')?.scrollIntoView({ behavior: 'smooth' })}>
								{t('build.title')} ↓
							</button>
						{:else if app.issue !== 'ImagePullFailed'}
							<button class="btn-ghost py-1.5" onclick={() => document.getElementById('logs')?.scrollIntoView({ behavior: 'smooth' })}>
								{t('app.seeLogs')} ↓
							</button>
						{/if}
					</div>
					{#if app.message}
						<details class="mt-3 text-xs text-red-800/80">
							<summary class="cursor-pointer select-none">{t('app.technicalDetail')}</summary>
							<p class="mt-1 font-mono break-all">{app.message}</p>
						</details>
					{/if}
				</div>
			</div>
		</div>
	{:else if app.phase === 'Building'}
		<div class="mb-6 flex items-center gap-3 rounded-lg border border-violet-200 bg-violet-50 px-4 py-3 text-sm text-violet-800">
			<span class="size-2 animate-pulse rounded-full bg-violet-500"></span>
			{t('build.firstBuildRunning')}
		</div>
	{:else if app.phase === 'Suspended'}
		<div class="mb-6 rounded-lg border border-orange-200 bg-orange-50 px-3 py-2 text-sm text-orange-800">{t('app.suspendedHint')}</div>
	{:else if app.phase === 'Sleeping'}
		<div class="mb-6 flex flex-wrap items-center justify-between gap-3 rounded-lg border border-indigo-200 bg-indigo-50 px-3 py-2 text-sm text-indigo-800">
			<span>{t('app.sleepingHint')}</span>
			<button class="btn-secondary px-2.5 py-1 text-xs" onclick={wake} disabled={waking}>{t('app.wake')}</button>
		</div>
		{#if wakeError}<p class="alert-error -mt-4 mb-6">{wakeError}</p>{/if}
	{:else if app.phase === 'Stopped'}
		<div class="mb-6 rounded-lg border border-zinc-200 bg-zinc-100 px-3 py-2 text-sm text-zinc-600">{t('app.stoppedHint')}</div>
	{:else if app.phase === 'Pending'}
		<div class="mb-6 rounded-lg border border-sky-200 bg-sky-50 px-3 py-2 text-sm text-sky-700">{t('app.pendingHint')}</div>
	{/if}

	<!-- Tarjetas de resumen -->
	<div class="mb-6 grid gap-4 md:grid-cols-3">
		<div class="card p-5">
			<div class="text-xs font-medium tracking-wide text-zinc-500 uppercase">{t('app.url')}</div>
			{#if app.url}
				<a href={app.url} target="_blank" rel="noopener noreferrer" class="mt-2 block truncate text-sm font-medium text-brand-700 hover:underline">
					{app.url.replace(/^https?:\/\//, '')}
				</a>
			{:else}
				<div class="mt-2 text-sm text-zinc-400">—</div>
			{/if}
			<div class="mt-1 text-xs text-zinc-500">{t('common.created', { when: i18n.ago(app.createdAt) })}</div>
		</div>

		<div class="card p-5">
			<div class="text-xs font-medium tracking-wide text-zinc-500 uppercase">{t('app.replicas')}</div>
			<div class="mt-2 flex items-center justify-between gap-3">
				<div class="text-2xl font-semibold tabular-nums">
					{app.readyReplicas}<span class="text-base font-normal text-zinc-400"> / {app.replicas}</span>
				</div>
				{#if canChange}
					<div class="flex items-center rounded-lg border border-zinc-200">
						<button class="px-3 py-1.5 text-zinc-600 hover:bg-zinc-50 disabled:opacity-30" disabled={app.replicas <= 0} onclick={() => scale(app.replicas - 1)} aria-label="-1">−</button>
						<span class="border-x border-zinc-200 px-3 py-1.5 text-sm tabular-nums">{app.replicas}</span>
						<button class="px-3 py-1.5 text-zinc-600 hover:bg-zinc-50 disabled:opacity-30" disabled={app.replicas >= 20} onclick={() => scale(app.replicas + 1)} aria-label="+1">+</button>
					</div>
				{/if}
			</div>
			<!-- Barra de réplicas listas -->
			<div class="mt-3 flex gap-1">
				{#each Array.from({ length: Math.max(app.replicas, 1) }, (_, i) => i) as i (i)}
					<div class="h-1.5 flex-1 rounded-full {app.replicas === 0 || app.phase === 'Suspended' || app.phase === 'Sleeping' ? 'bg-zinc-200' : i < app.readyReplicas ? 'bg-emerald-500' : 'bg-amber-300'}"></div>
				{/each}
			</div>
			{#if scaleError}<p class="mt-2 text-xs text-red-600">{scaleError}</p>{/if}
		</div>

		<div class="card p-5">
			<div class="text-xs font-medium tracking-wide text-zinc-500 uppercase">{t('app.status')}</div>
			<div class="mt-2 flex items-center justify-between gap-3">
				<StatusBadge phase={app.phase} />
				{#if app.restarts > 0}
					<span class="text-xs text-zinc-500">{t('app.restarts', { count: app.restarts })}</span>
				{/if}
			</div>
			{#if canChange}
				<div class="mt-3 flex gap-2">
					{#if app.replicas === 0}
						<button class="btn-secondary flex-1 py-1.5" onclick={() => scale(1)}>▶ {t('app.start')}</button>
					{:else}
						<button class="btn-secondary flex-1 py-1.5" onclick={restart} disabled={restarting} title={t('app.restartHint')}>
							↻ {restarting ? t('app.restarting') : t('app.restart')}
						</button>
						<button class="btn-secondary flex-1 py-1.5" onclick={() => scale(0)}>■ {t('app.stop')}</button>
					{/if}
				</div>
			{/if}

		</div>
	</div>

	<!-- Despliegues (apps que se construyen desde Git) -->
	{#if app.source}
		<DeploymentsSection {app} builds={appBuilds} {appPath} canEdit={canChange} />
	{/if}

	<!-- Logs -->
	<section id="logs" class="keep-dark mb-6 scroll-mt-20 overflow-hidden rounded-xl border border-zinc-800 bg-zinc-950 shadow-sm">
		<div class="flex items-center justify-between border-b border-zinc-800 px-4 py-2.5">
			<div class="flex items-center gap-2 text-sm font-medium text-zinc-200">
				<span class="size-2 rounded-full {logs?.lines.length ? 'bg-emerald-400' : 'bg-zinc-600'}"></span>
				{t('app.logs')}
			</div>
			<div class="flex items-center gap-3 text-xs text-zinc-400">
				<label class="flex cursor-pointer items-center gap-1.5">
					<input type="checkbox" class="accent-brand-500" bind:checked={follow} />
					{t('app.logsFollow')}
				</label>
				<button class="hover:text-zinc-100" onclick={() => logs?.clear()}>{t('app.logsClear')}</button>
			</div>
		</div>
		<div bind:this={logBox} class="h-80 overflow-y-auto px-4 py-3 font-mono text-xs leading-relaxed">
			{#each logs?.lines ?? [] as l (l.id)}
				{#if l.system}
					<div class="my-1 flex items-center gap-2 text-[11px] text-zinc-500 select-none">
						<span class="h-px flex-1 bg-zinc-800"></span>
						<span class={markerStyle[l.system].color}>
							{markerStyle[l.system].icon}
							{t(markerStyle[l.system].text, { pod: shortPod(l.pod) ?? l.pod })}
						</span>
						<span class="h-px flex-1 bg-zinc-800"></span>
					</div>
				{:else}
					<div class="flex gap-3 whitespace-pre-wrap break-all text-zinc-300 hover:bg-white/5">
						<span class="shrink-0 select-none {podColor(l.pod)}" title={l.pod}>{shortPod(l.pod)}</span>
						<span>{l.line}</span>
					</div>
				{/if}
			{:else}
				<div class="text-zinc-500">{logs?.info ? t('app.logsNoReplicas') : t('app.logsWaiting')}</div>
			{/each}
		</div>
	</section>

	<!-- Configuración -->
	<form class="card mb-6" onsubmit={save}>
		<div class="border-b border-zinc-100 px-5 py-4">
			<h2 class="font-semibold">{t('app.config')}</h2>
		</div>
		<div class="space-y-5 px-5 py-5">
			{#if source}
				<SourceFields bind:source disabled={!canChange} idPrefix="cfg-src" />
				<div class="w-40">
					<label class="label" for="port">{t('app.port')}</label>
					<input id="port" class="input" type="number" min="1" max="65535" bind:value={port} disabled={!canChange} required />
				</div>
			{:else}
				<div class="grid gap-4 sm:grid-cols-[1fr_140px]">
					<div>
						<label class="label" for="image">{t('app.image')}</label>
						<input id="image" class="input font-mono" bind:value={image} disabled={!canChange} required spellcheck="false" />
					</div>
					<div>
						<label class="label" for="port">{t('app.port')}</label>
						<input id="port" class="input" type="number" min="1" max="65535" bind:value={port} disabled={!canChange} required />
					</div>
				</div>
			{/if}
			<div>
				<span class="label">{t('app.env')}</span>
				<EnvEditor bind:env disabled={!canChange} {savedSecrets} provided={database ? DATABASE_ENV_KEYS : []} />
			</div>
			<div class="grid gap-5 lg:grid-cols-[minmax(0,1fr)_minmax(0,2fr)]">
				<div>
					<label class="label" for="database">{t('app.database')}</label>
					<select id="database" class="input" bind:value={database} disabled={!canChange}>
						<option value="">{t('app.databaseNone')}</option>
						{#each live?.databases ?? [] as db (db.name)}<option value={db.name}>{db.name} · Postgres {db.version}</option>{/each}
					</select>
					<p class="hint">{t('app.databaseHint')}</p>
				</div>
				<div>
					<span class="label">{t('app.routes')}</span>
					<p class="hint mt-0 mb-2">{t('app.routesHint')}</p>
					<RoutesEditor bind:routes targets={routeTargets} {host} disabled={!canChange} />
				</div>
				<label class="flex items-start gap-2.5 text-sm">
					<input type="checkbox" class="mt-0.5 size-4 rounded border-zinc-300 text-brand-600" bind:checked={autoSleep} disabled={!canChange} />
					<span>
						<span class="font-medium text-zinc-700">{t('app.autoSleep')}</span>
						<span class="hint mt-0.5 block">{t('app.autoSleepHint')}</span>
					</span>
				</label>
			</div>
			{#if formError}<p class="alert-error">{formError}</p>{/if}
		</div>
		{#if canChange}
			<div class="flex items-center justify-end gap-3 rounded-b-xl border-t border-zinc-100 bg-zinc-50/60 px-5 py-3">
				{#if saved}<span class="text-sm text-emerald-600">✓ {t('app.saved')}</span>{/if}
				{#if dirty}
					<button type="button" class="btn-ghost" onclick={() => app && resetForm(app)}>{t('common.cancel')}</button>
				{/if}
				<button class="btn-primary" disabled={!dirty || saving}>{saving ? t('common.saving') : t('common.save')}</button>
			</div>
		{/if}
	</form>

	<!-- Zona de peligro -->
	{#if canEdit}
		<section class="rounded-xl border border-red-200 bg-surface">
			<div class="flex flex-wrap items-center justify-between gap-4 px-5 py-4">
				<div>
					<h2 class="font-semibold text-red-700">{t('app.danger')}</h2>
					<p class="text-sm text-zinc-500">{t('app.deleteWarning')}</p>
				</div>
				<button class="btn-danger" onclick={() => ((deleting = true), (confirmText = ''))}>{t('app.delete')}</button>
			</div>
		</section>
	{/if}
{/if}

<Modal bind:open={deleting} title={t('app.delete')} description={t('app.deleteWarning')}>
	<div class="space-y-4">
		<div>
			<label class="label" for="confirm-app">{t('common.confirmDelete', { name: appName })}</label>
			<input id="confirm-app" class="input font-mono" bind:value={confirmText} autocomplete="off" />
		</div>
		{#if deleteError}<p class="alert-error">{deleteError}</p>{/if}
		<div class="flex justify-end gap-2">
			<button class="btn-secondary" onclick={() => (deleting = false)}>{t('common.cancel')}</button>
			<button class="btn-danger" disabled={confirmText !== appName} onclick={deleteApp}>{t('common.delete')}</button>
		</div>
	</div>
</Modal>
