<script lang="ts">
	import { api } from '#lib/api/client.ts';
	import Modal from '#lib/components/Modal.svelte';
	import { gradientFor } from '#lib/utils/format.ts';
	import { i18n, t } from '#lib/i18n/index.svelte.ts';
	import type { UserRow } from '#lib/api/types.ts';

	let users = $state<UserRow[] | null>(null);
	let loadError = $state<string | null>(null);

	const load = () =>
		api.get<UserRow[]>('/users').then(
			(u) => (users = u),
			(e) => (loadError = i18n.error(e))
		);
	$effect(() => {
		load();
	});

	let creating = $state(false);
	let name = $state('');
	let email = $state('');
	let password = $state('');
	let isAdmin = $state(false);
	let formError = $state<string | null>(null);

	function openCreate() {
		name = email = password = '';
		isAdmin = false;
		formError = null;
		creating = true;
	}

	async function create(e: SubmitEvent) {
		e.preventDefault();
		formError = null;
		try {
			await api.post('/users', { name, email, password, isAdmin });
			creating = false;
			await load();
		} catch (err) {
			formError = i18n.error(err);
		}
	}
</script>

<div class="mb-8 flex flex-wrap items-end justify-between gap-4">
	<div>
		<h1 class="text-2xl font-semibold tracking-tight">{t('users.title')}</h1>
		<p class="mt-1 text-sm text-zinc-500">{t('users.subtitle')}</p>
	</div>
	<button class="btn-primary" onclick={openCreate}>+ {t('users.new')}</button>
</div>

{#if loadError}
	<p class="alert-error">{loadError}</p>
{:else if users}
	<div class="card divide-y divide-zinc-100">
		{#each users as user (user.id)}
			<div class="flex items-center gap-3 px-4 py-3">
				<div class="flex size-9 shrink-0 items-center justify-center rounded-full bg-gradient-to-br text-xs font-semibold text-white {gradientFor(user.email)}">
					{user.name.slice(0, 1).toUpperCase()}
				</div>
				<div class="min-w-0 flex-1">
					<div class="truncate text-sm font-medium">{user.name}</div>
					<div class="truncate text-xs text-zinc-500">{user.email}</div>
				</div>
				{#if user.isAdmin}
					<span class="rounded-full bg-brand-50 px-2 py-0.5 text-xs font-medium text-brand-700 ring-1 ring-brand-600/20 ring-inset">{t('users.adminBadge')}</span>
				{/if}
				<span class="hidden w-32 text-right text-xs text-zinc-400 sm:block">{i18n.ago(user.createdAt)}</span>
			</div>
		{/each}
	</div>
{/if}

<Modal bind:open={creating} title={t('users.new')} description={t('users.subtitle')}>
	<form class="space-y-4" onsubmit={create}>
		<div>
			<label class="label" for="u-name">{t('common.name')}</label>
			<input id="u-name" class="input" bind:value={name} required />
		</div>
		<div>
			<label class="label" for="u-email">{t('common.email')}</label>
			<input id="u-email" class="input" type="email" bind:value={email} required />
		</div>
		<div>
			<label class="label" for="u-password">{t('common.password')}</label>
			<input id="u-password" class="input" type="password" bind:value={password} required minlength="8" autocomplete="new-password" />
			<p class="hint">{t('auth.passwordHint')}</p>
		</div>
		<label class="flex items-center gap-2 text-sm text-zinc-700">
			<input type="checkbox" class="accent-brand-600" bind:checked={isAdmin} />
			{t('users.admin')}
		</label>
		{#if formError}<p class="alert-error">{formError}</p>{/if}
		<div class="flex justify-end gap-2 pt-2">
			<button type="button" class="btn-secondary" onclick={() => (creating = false)}>{t('common.cancel')}</button>
			<button class="btn-primary">{t('common.create')}</button>
		</div>
	</form>
</Modal>
