<script lang="ts">
	import { goto } from '$app/navigation';
	import { page } from '$app/state';
	import { api, projectPath } from '#lib/api/client.ts';
	import DatabasesSection from '#lib/components/DatabasesSection.svelte';
	import EmptyState from '#lib/components/EmptyState.svelte';
	import EnvEditor from '#lib/components/EnvEditor.svelte';
	import Expiry from '#lib/components/Expiry.svelte';
	import UsageCard from '#lib/components/UsageCard.svelte';
	import SourceFields from '#lib/components/SourceFields.svelte';
	import Modal from '#lib/components/Modal.svelte';
	import StatusBadge from '#lib/components/StatusBadge.svelte';
	import { slugify } from '#lib/utils/format.ts';
	import { i18n, t } from '#lib/i18n/index.svelte.ts';
	import { ProjectLive } from '#lib/stores/live.svelte.ts';
	import { session } from '#lib/stores/session.svelte.ts';
	import { can, DATABASE_ENV_KEYS, effectiveExpiry, type AppView, type EnvVar, type GitSource, type Org, type Project } from '#lib/api/types.ts';

	const orgSlug = $derived(page.params.org as string);
	const projectSlug = $derived(page.params.project as string);
	const base = $derived(projectPath(orgSlug, projectSlug));

	let org = $state<Org | null>(null);
	let project = $state<Project | null>(null);
	let loadError = $state<string | null>(null);
	let live = $state<ProjectLive | null>(null);

	$effect(() => {
		const path = base;
		loadError = null;
		Promise.all([api.get<Org>(`/orgs/${orgSlug}`), api.get<Project>(path)]).then(
			([o, p]) => ((org = o), (project = p)),
			(e) => (loadError = i18n.error(e))
		);
		// Estado en vivo de las apps (SSE). Se cierra al salir de la página.
		const stream = new ProjectLive(path);
		stream.start();
		live = stream;
		return () => stream.stop();
	});

	/** Vencido (por su fecha o la de la organización): se puede ver y borrar, no cambiar. */
	const expired = $derived.by(() => {
		const at = effectiveExpiry(project?.expiresAt, org?.expiresAt);
		return !!at && Date.parse(at) <= Date.now();
	});
	const canEdit = $derived(can(org?.role, 'developer') && !expired);
	const canAdmin = $derived(can(org?.role, 'admin'));

	// ---- Fecha de término ----
	let expiry = $state<Expiry | null>(null);

	async function saveExpiry(expiresAt: string | null) {
		project = await api.put<Project>(`${base}/expiration`, { expiresAt });
	}

	// ---- Nueva app ----
	let creating = $state(false);
	let name = $state('');
	let nameEdited = $state(false);
	let image = $state('');
	let port = $state(8080);
	let replicas = $state(1);
	let env = $state<EnvVar[]>([]);
	let database = $state('');
	let autoSleep = $state(false);
	let origin = $state<'image' | 'git'>('image');
	let source = $state<GitSource>(emptySource());
	let formError = $state<string | null>(null);
	let busy = $state(false);

	function emptySource(): GitSource {
		return { repo: '', branch: 'main', context: '.', dockerfile: 'Dockerfile', autoDeploy: true };
	}

	// Sugerimos el nombre a partir de la imagen ("ghcr.io/acme/web-api:1.2" → "web-api")
	// o del repo/carpeta ("github.com/acme/shop" + "server" → "server").
	$effect(() => {
		if (nameEdited) return;
		if (origin === 'image') {
			const last = image.split('/').pop() ?? '';
			name = slugify(last.split(/[:@]/)[0], 40);
		} else {
			const folder = source.context.replace(/^\.?\/?/, '').split('/').filter(Boolean).pop();
			const repo = source.repo.replace(/\.git$/, '').split('/').filter(Boolean).pop();
			name = slugify(folder || repo || '', 40);
		}
	});

	function openCreate() {
		name = '';
		nameEdited = false;
		image = '';
		port = 8080;
		replicas = 1;
		env = [];
		database = '';
		autoSleep = false;
		origin = 'image';
		source = emptySource();
		formError = null;
		creating = true;
	}

	async function createApp(e: SubmitEvent) {
		e.preventDefault();
		busy = true;
		formError = null;
		try {
			const app = await api.post<AppView>(`${base}/apps`, {
				name,
				...(origin === 'git' ? { source } : { image }),
				port,
				replicas,
				env: env.filter((v) => v.name.trim()),
				database: database || null,
				autoSleep
			});
			live?.upsert(app);
			creating = false;
		} catch (err) {
			formError = i18n.error(err);
		} finally {
			busy = false;
		}
	}

	// ---- Eliminar proyecto ----
	let deleting = $state(false);
	let confirmText = $state('');
	let deleteError = $state<string | null>(null);

	async function deleteProject() {
		deleteError = null;
		try {
			await api.del(base);
			await goto(`/orgs/${orgSlug}`);
		} catch (err) {
			deleteError = i18n.error(err);
		}
	}
</script>

{#if loadError}
	<p class="alert-error">{loadError}</p>
{:else if project && live}
	<div class="mb-8 flex flex-wrap items-end justify-between gap-4">
		<div>
			<h1 class="text-2xl font-semibold tracking-tight">{project.name}</h1>
			<p class="mt-1 flex items-center gap-3 text-sm text-zinc-500">
				<span class="font-mono">{t('org.namespace', { ns: project.namespace })}</span>
				<span class="inline-flex items-center gap-1.5 text-xs">
					<span class="size-1.5 rounded-full {live.connected ? 'bg-emerald-500' : 'bg-zinc-300'}"></span>
					{live.connected ? t('project.live') : t('project.connecting')}
				</span>
			</p>
		</div>
		<div class="flex gap-2">
			{#if canAdmin && !project.expiresAt}
				<button class="btn-ghost text-zinc-500" onclick={() => expiry?.edit()}>{t('expiry.set')}</button>
			{/if}
			{#if canAdmin}
				<button class="btn-ghost text-zinc-500 hover:text-red-600" onclick={() => ((deleting = true), (confirmText = ''))}>
					{t('project.delete')}
				</button>
			{/if}
			{#if canEdit && live.apps.length > 0}
				<button class="btn-primary" onclick={openCreate}>+ {t('project.newApp')}</button>
			{/if}
		</div>
	</div>

	<Expiry bind:this={expiry} kind="project" own={project.expiresAt} inherited={org?.expiresAt} canEdit={canAdmin} save={saveExpiry} />
	<UsageCard {base} canSetQuota={!!session.user?.isAdmin} />

	{#if !live.loaded}
		<div class="space-y-3">
			{#each [1, 2] as i (i)}<div class="card h-20 animate-pulse bg-zinc-100"></div>{/each}
		</div>
	{:else if live.apps.length === 0}
		<EmptyState title={t('project.noApps')} hint={t('project.noAppsHint')}>
			{#snippet icon()}
				<svg class="size-6" fill="none" viewBox="0 0 24 24" stroke-width="1.6" stroke="currentColor">
					<path stroke-linecap="round" stroke-linejoin="round" d="M15.59 14.37a6 6 0 0 1-5.84 7.38v-4.8m5.84-2.58a14.98 14.98 0 0 0 6.16-12.12A14.98 14.98 0 0 0 9.63 8.41m5.96 5.96a14.926 14.926 0 0 1-5.841 2.58m-.119-8.54a6 6 0 0 0-7.381 5.84h4.8m2.581-5.84a14.927 14.927 0 0 0-2.58 5.84m2.699 2.7c-.103.021-.207.041-.311.06a15.09 15.09 0 0 1-2.448-2.448 14.9 14.9 0 0 1 .06-.312m-2.24 2.39a4.493 4.493 0 0 0-1.757 4.306 4.493 4.493 0 0 0 4.306-1.758M16.5 9a1.5 1.5 0 1 1-3 0 1.5 1.5 0 0 1 3 0Z" />
				</svg>
			{/snippet}
			{#snippet action()}
				{#if canEdit}<button class="btn-primary" onclick={openCreate}>+ {t('project.newApp')}</button>{/if}
			{/snippet}
		</EmptyState>
	{:else}
		<div class="card divide-y divide-zinc-100">
			{#each live.apps as app (app.name)}
				<a
					href="/orgs/{orgSlug}/{projectSlug}/{app.name}"
					class="group flex flex-wrap items-center gap-x-6 gap-y-2 px-5 py-4 transition hover:bg-zinc-50/80"
				>
					<div class="flex min-w-0 flex-1 items-center gap-3">
						<div class="flex size-9 shrink-0 items-center justify-center rounded-lg bg-zinc-100 text-zinc-500 group-hover:bg-brand-50 group-hover:text-brand-600">
							<svg class="size-5" fill="none" viewBox="0 0 24 24" stroke-width="1.6" stroke="currentColor">
								<path stroke-linecap="round" stroke-linejoin="round" d="m6.75 7.5 3 2.25-3 2.25m4.5 0h3m-9 8.25h13.5A2.25 2.25 0 0 0 21 18V6a2.25 2.25 0 0 0-2.25-2.25H5.25A2.25 2.25 0 0 0 3 6v12a2.25 2.25 0 0 0 2.25 2.25Z" />
							</svg>
						</div>
						<div class="min-w-0">
							<div class="truncate font-semibold group-hover:text-brand-700">{app.name}</div>
							{#if app.issue}
								<div class="truncate text-xs font-medium text-red-600">
									{t(`issue.${app.issue}` as const, { port: app.port })}
								</div>
							{:else if app.source}
								<div class="truncate font-mono text-xs text-zinc-500">
									⎇ {app.source.repo.replace('https://', '')} · {app.source.branch}
								</div>
							{:else}
								<div class="truncate font-mono text-xs text-zinc-500">{app.image}</div>
							{/if}
						</div>
					</div>
					<div class="hidden w-56 truncate text-sm md:block">
						{#if app.url && app.phase !== 'Stopped'}
							<span class="text-zinc-600">{app.url.replace(/^https?:\/\//, '')}</span>
						{/if}
					</div>
					<div class="w-24 text-xs text-zinc-500">
						{t('project.replicas', { ready: app.readyReplicas, total: app.replicas })}
					</div>
					<div class="w-32 text-right"><StatusBadge phase={app.phase} /></div>
				</a>
			{/each}
		</div>
	{/if}

	{#if live.databasesLoaded}
		<DatabasesSection base={base} databases={live.databases} apps={live.apps} canEdit={can(org?.role, 'developer')} canCreate={canEdit} />
	{/if}
{:else}
	<div class="h-40 animate-pulse rounded-xl bg-zinc-100"></div>
{/if}

<Modal bind:open={creating} title={t('project.newApp')} description={t('project.noAppsHint')}>
	<form class="space-y-4" onsubmit={createApp}>
		<div class="flex rounded-lg border border-zinc-200 p-1 text-sm" role="tablist" aria-label={t('src.title')}>
			{#each [['image', t('src.image')], ['git', t('src.git')]] as const as [key, label] (key)}
				<button
					type="button"
					role="tab"
					aria-selected={origin === key}
					class="flex-1 rounded-md px-3 py-1.5 font-medium transition {origin === key ? 'bg-zinc-900 text-zinc-50' : 'text-zinc-600 hover:text-zinc-900'}"
					onclick={() => (origin = key)}
				>
					{label}
				</button>
			{/each}
		</div>
		{#if origin === 'image'}
			<div>
				<label class="label" for="a-image">{t('app.image')}</label>
				<!-- svelte-ignore a11y_autofocus -->
				<input id="a-image" class="input font-mono" bind:value={image} placeholder="nginx:1.27" required autofocus spellcheck="false" />
				<p class="hint">{t('app.imageHint')}</p>
			</div>
		{:else}
			<SourceFields bind:source idPrefix="a-src" />
			<p class="hint -mt-1">{t('src.firstBuild')}</p>
		{/if}
		<div class="grid grid-cols-[1fr_100px_100px] gap-3">
			<div>
				<label class="label" for="a-name">{t('common.name')}</label>
				<input id="a-name" class="input font-mono" bind:value={name} oninput={() => (nameEdited = true)} required minlength="2" maxlength="40" />
			</div>
			<div>
				<label class="label" for="a-port">{t('app.port')}</label>
				<input id="a-port" class="input" type="number" min="1" max="65535" bind:value={port} required />
			</div>
			<div>
				<label class="label" for="a-replicas">{t('app.replicas')}</label>
				<input id="a-replicas" class="input" type="number" min="0" max="20" bind:value={replicas} required />
			</div>
		</div>
		<p class="hint -mt-2">{t('app.portHint')}</p>
		{#if live && live.databases.length > 0}
			<div>
				<label class="label" for="a-db">{t('app.database')}</label>
				<select id="a-db" class="input" bind:value={database}>
					<option value="">{t('app.databaseNone')}</option>
					{#each live.databases as db (db.name)}<option value={db.name}>{db.name} · Postgres {db.version}</option>{/each}
				</select>
				<p class="hint">{t('app.databaseHint')}</p>
			</div>
		{/if}
		<div>
			<span class="label">{t('app.env')}</span>
			<EnvEditor bind:env provided={database ? DATABASE_ENV_KEYS : []} />
		</div>
		<label class="flex items-start gap-2.5 text-sm">
			<input type="checkbox" class="mt-0.5 size-4 rounded border-zinc-300 text-brand-600" bind:checked={autoSleep} />
			<span>
				<span class="font-medium text-zinc-700">{t('app.autoSleep')}</span>
				<span class="hint mt-0.5 block">{t('app.autoSleepHint')}</span>
			</span>
		</label>
		{#if formError}<p class="alert-error">{formError}</p>{/if}
		<div class="flex justify-end gap-2 pt-2">
			<button type="button" class="btn-secondary" onclick={() => (creating = false)}>{t('common.cancel')}</button>
			<button class="btn-primary" disabled={busy}>{t('common.create')}</button>
		</div>
	</form>
</Modal>

<Modal bind:open={deleting} title={t('project.delete')} description={t('project.deleteWarning')}>
	<div class="space-y-4">
		<div>
			<label class="label" for="confirm">{t('common.confirmDelete', { name: projectSlug })}</label>
			<input id="confirm" class="input font-mono" bind:value={confirmText} autocomplete="off" />
		</div>
		{#if deleteError}<p class="alert-error">{deleteError}</p>{/if}
		<div class="flex justify-end gap-2">
			<button class="btn-secondary" onclick={() => (deleting = false)}>{t('common.cancel')}</button>
			<button class="btn-danger" disabled={confirmText !== projectSlug} onclick={deleteProject}>{t('common.delete')}</button>
		</div>
	</div>
</Modal>
