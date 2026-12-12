<script lang="ts">
	import { api } from '#lib/api/client.ts';
	import {
		POSTGRES_VERSIONS,
		type AppView,
		type DatabaseCredentials,
		type DatabasePhase,
		type DatabaseView
	} from '#lib/api/types.ts';
	import Modal from '#lib/components/Modal.svelte';
	import { i18n, t } from '#lib/i18n/index.svelte.ts';

	let {
		base,
		databases,
		apps,
		canEdit,
		canCreate = canEdit
	}: {
		/** Ruta de la API del proyecto. */
		base: string;
		databases: DatabaseView[];
		apps: AppView[];
		canEdit: boolean;
		/** Falso en un proyecto vencido: se ven y borran, pero no se crean. */
		canCreate?: boolean;
	} = $props();

	const phaseStyle: Record<DatabasePhase, string> = {
		Ready: 'bg-emerald-50 text-emerald-700 ring-emerald-600/20',
		Provisioning: 'bg-amber-50 text-amber-700 ring-amber-600/20',
		Pending: 'bg-sky-50 text-sky-700 ring-sky-600/20',
		Failed: 'bg-red-50 text-red-700 ring-red-600/20',
		Suspended: 'bg-orange-50 text-orange-700 ring-orange-600/20'
	};
	const usedBy = (db: string) => apps.filter((a) => a.database === db).map((a) => a.name);

	// ---- Crear ----
	let creating = $state(false);
	let name = $state('db');
	let version = $state(POSTGRES_VERSIONS[0]);
	let storage = $state('1Gi');
	let createError = $state<string | null>(null);
	let busy = $state(false);

	function openCreate() {
		name = databases.some((d) => d.name === 'db') ? '' : 'db';
		version = POSTGRES_VERSIONS[0];
		storage = '1Gi';
		createError = null;
		creating = true;
	}

	async function create(e: SubmitEvent) {
		e.preventDefault();
		busy = true;
		createError = null;
		try {
			await api.post(`${base}/databases`, { name, version, storage });
			creating = false;
		} catch (err) {
			createError = i18n.error(err);
		} finally {
			busy = false;
		}
	}

	// ---- Credenciales ----
	let viewing = $state<DatabaseView | null>(null);
	let credentials = $state<DatabaseCredentials | null>(null);
	let reveal = $state(false);
	let copied = $state<string | null>(null);
	let credError = $state<string | null>(null);
	let showCredentials = $state(false);

	async function openCredentials(db: DatabaseView) {
		viewing = db;
		credentials = null;
		reveal = false;
		credError = null;
		showCredentials = true;
		try {
			credentials = await api.get<DatabaseCredentials>(`${base}/databases/${db.name}/credentials`);
		} catch (err) {
			credError = i18n.error(err);
		}
	}

	async function copy(label: string, value: string) {
		await navigator.clipboard.writeText(value);
		copied = label;
		setTimeout(() => (copied = null), 1500);
	}

	const mask = (value: string, secret: string) => (reveal ? value : value.replaceAll(secret, '••••••••'));

	// ---- Eliminar ----
	let deleting = $state<DatabaseView | null>(null);
	let showDelete = $state(false);
	let confirmText = $state('');
	let deleteError = $state<string | null>(null);

	function openDelete(db: DatabaseView) {
		deleting = db;
		confirmText = '';
		deleteError = null;
		showDelete = true;
	}

	async function remove() {
		if (!deleting) return;
		deleteError = null;
		try {
			await api.del(`${base}/databases/${deleting.name}`);
			showDelete = false;
		} catch (err) {
			deleteError = i18n.error(err);
		}
	}
</script>

<section class="mt-10">
	<div class="mb-3 flex items-center justify-between">
		<h2 class="text-lg font-semibold tracking-tight">{t('db.title')}</h2>
		{#if canCreate && databases.length > 0}
			<button class="btn-secondary" onclick={openCreate}>+ {t('db.new')}</button>
		{/if}
	</div>

	{#if databases.length === 0}
		<div class="card flex flex-wrap items-center justify-between gap-4 border-dashed px-5 py-4">
			<div class="flex items-center gap-3">
				<div class="flex size-9 items-center justify-center rounded-lg bg-sky-50 text-sky-600">
					<svg class="size-5" fill="none" viewBox="0 0 24 24" stroke-width="1.6" stroke="currentColor">
						<path stroke-linecap="round" stroke-linejoin="round" d="M20.25 6.375c0 2.278-3.694 4.125-8.25 4.125S3.75 8.653 3.75 6.375m16.5 0c0-2.278-3.694-4.125-8.25-4.125S3.75 4.097 3.75 6.375m16.5 0v11.25c0 2.278-3.694 4.125-8.25 4.125s-8.25-1.847-8.25-4.125V6.375m16.5 0v3.75m-16.5-3.75v3.75m16.5 0v3.75C20.25 16.153 16.556 18 12 18s-8.25-1.847-8.25-4.125v-3.75m16.5 0c0 2.278-3.694 4.125-8.25 4.125s-8.25-1.847-8.25-4.125" />
					</svg>
				</div>
				<div>
					<div class="text-sm font-medium">{t('db.empty')}</div>
					<div class="text-xs text-zinc-500">{t('db.emptyHint')}</div>
				</div>
			</div>
			{#if canCreate}<button class="btn-secondary" onclick={openCreate}>+ {t('db.new')}</button>{/if}
		</div>
	{:else}
		<div class="grid gap-4 sm:grid-cols-2 lg:grid-cols-3">
			{#each databases as db (db.name)}
				{@const linked = usedBy(db.name)}
				<div class="card p-5">
					<div class="flex items-start justify-between gap-3">
						<div class="flex min-w-0 items-center gap-3">
							<div class="flex size-9 shrink-0 items-center justify-center rounded-lg bg-sky-50 text-sky-600">
								<svg class="size-5" fill="none" viewBox="0 0 24 24" stroke-width="1.6" stroke="currentColor">
									<path stroke-linecap="round" stroke-linejoin="round" d="M20.25 6.375c0 2.278-3.694 4.125-8.25 4.125S3.75 8.653 3.75 6.375m16.5 0c0-2.278-3.694-4.125-8.25-4.125S3.75 4.097 3.75 6.375m16.5 0v11.25c0 2.278-3.694 4.125-8.25 4.125s-8.25-1.847-8.25-4.125V6.375" />
								</svg>
							</div>
							<div class="min-w-0">
								<div class="truncate font-semibold">{db.name}</div>
								<div class="text-xs text-zinc-500">Postgres {db.version} · {db.storage}</div>
							</div>
						</div>
						<span class="inline-flex items-center rounded-full px-2 py-0.5 text-xs font-medium whitespace-nowrap ring-1 ring-inset {phaseStyle[db.phase]}">
							{t(`db.phase.${db.phase}` as const)}
						</span>
					</div>
					{#if db.issue}
						<p class="mt-3 text-xs font-medium text-red-600">{t(`issue.${db.issue}` as const, { port: db.port })}</p>
					{/if}
					<dl class="mt-4 space-y-1 text-xs">
						<div class="flex justify-between gap-2">
							<dt class="text-zinc-500">{t('db.internalHost')}</dt>
							<dd class="font-mono text-zinc-700">{db.host}:{db.port}</dd>
						</div>
						<div class="truncate text-zinc-500">
							{linked.length ? t('db.usedBy', { apps: linked.join(', ') }) : t('db.notUsed')}
						</div>
					</dl>
					{#if canEdit}
						<div class="mt-4 flex gap-2">
							<button class="btn-secondary flex-1 py-1.5 text-xs" onclick={() => openCredentials(db)}>{t('db.credentials')}</button>
							<button
								class="btn-ghost px-2 text-zinc-400 hover:text-red-600"
								aria-label={t('db.delete')}
								title={t('db.delete')}
								onclick={() => openDelete(db)}
							>
								<svg class="size-4" fill="none" viewBox="0 0 24 24" stroke-width="1.8" stroke="currentColor">
									<path stroke-linecap="round" stroke-linejoin="round" d="m14.74 9-.346 9m-4.788 0L9.26 9m9.968-3.21c.342.052.682.107 1.022.166m-1.022-.165L18.16 19.673a2.25 2.25 0 0 1-2.244 2.077H8.084a2.25 2.25 0 0 1-2.244-2.077L4.772 5.79m14.456 0a48.108 48.108 0 0 0-3.478-.397m-12 .562c.34-.059.68-.114 1.022-.165m0 0a48.11 48.11 0 0 1 3.478-.397m7.5 0v-.916c0-1.18-.91-2.164-2.09-2.201a51.964 51.964 0 0 0-3.32 0c-1.18.037-2.09 1.022-2.09 2.201v.916m7.5 0a48.667 48.667 0 0 0-7.5 0" />
								</svg>
							</button>
						</div>
					{/if}
				</div>
			{/each}
		</div>
	{/if}
</section>

<Modal bind:open={creating} title={t('db.new')} description={t('db.newHint')}>
	<form class="space-y-4" onsubmit={create}>
		<div>
			<label class="label" for="db-name">{t('common.name')}</label>
			<!-- svelte-ignore a11y_autofocus -->
			<input id="db-name" class="input font-mono" bind:value={name} placeholder={t('db.namePlaceholder')} required minlength="2" maxlength="40" autofocus />
			<p class="hint">{t('common.slugHint')}</p>
		</div>
		<div class="grid grid-cols-2 gap-3">
			<div>
				<label class="label" for="db-version">{t('db.version')}</label>
				<select id="db-version" class="input" bind:value={version}>
					{#each POSTGRES_VERSIONS as v, i (v)}
						<option value={v}>Postgres {v}{i === 0 ? ` (${t('db.recommended')})` : ''}</option>
					{/each}
				</select>
			</div>
			<div>
				<label class="label" for="db-storage">{t('db.storage')}</label>
				<select id="db-storage" class="input" bind:value={storage}>
					{#each ['1Gi', '5Gi', '10Gi', '20Gi'] as size (size)}<option value={size}>{size.replace('Gi', ' GB')}</option>{/each}
				</select>
			</div>
		</div>
		{#if createError}<p class="alert-error">{createError}</p>{/if}
		<div class="flex justify-end gap-2 pt-2">
			<button type="button" class="btn-secondary" onclick={() => (creating = false)}>{t('common.cancel')}</button>
			<button class="btn-primary" disabled={busy}>{t('common.create')}</button>
		</div>
	</form>
</Modal>

<Modal bind:open={showCredentials} title="{t('db.credentials')} · {viewing?.name ?? ''}" description={t('db.credentialsHint')}>
	{#if credError}
		<p class="alert-error">{credError}</p>
	{:else if !credentials}
		<p class="text-sm text-zinc-500">{t('common.loading')}</p>
	{:else}
		{@const rows = [
			['URL', mask(credentials.url, credentials.password), credentials.url],
			['Host', credentials.host, credentials.host],
			['Port', credentials.port, credentials.port],
			['User', credentials.user, credentials.user],
			['Password', reveal ? credentials.password : '••••••••', credentials.password],
			['Database', credentials.database, credentials.database]
		]}
		<dl class="divide-y divide-zinc-100 rounded-lg border border-zinc-200">
			{#each rows as [label, shown, value] (label)}
				<div class="flex items-center gap-3 px-3 py-2">
					<dt class="w-20 shrink-0 text-xs text-zinc-500">{label}</dt>
					<dd class="min-w-0 flex-1 truncate font-mono text-xs">{shown}</dd>
					<button type="button" class="text-xs text-brand-700 hover:underline" onclick={() => copy(label, value)}>
						{copied === label ? t('db.copied') : t('db.copy')}
					</button>
				</div>
			{/each}
		</dl>
		<label class="mt-3 flex items-center gap-2 text-sm text-zinc-600">
			<input type="checkbox" class="accent-brand-600" bind:checked={reveal} />
			{t('db.show')}
		</label>
	{/if}
</Modal>

<Modal bind:open={showDelete} title={t('db.delete')} description={t('db.deleteWarning')}>
	<div class="space-y-4">
		<div>
			<label class="label" for="confirm-db">{t('common.confirmDelete', { name: deleting?.name ?? '' })}</label>
			<input id="confirm-db" class="input font-mono" bind:value={confirmText} autocomplete="off" />
		</div>
		{#if deleteError}<p class="alert-error">{deleteError}</p>{/if}
		<div class="flex justify-end gap-2">
			<button class="btn-secondary" onclick={() => (showDelete = false)}>{t('common.cancel')}</button>
			<button class="btn-danger" disabled={confirmText !== deleting?.name} onclick={remove}>{t('common.delete')}</button>
		</div>
	</div>
</Modal>
