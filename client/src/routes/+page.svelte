<script lang="ts">
	import { goto } from '$app/navigation';
	import { api } from '#lib/api/client.ts';
	import EmptyState from '#lib/components/EmptyState.svelte';
	import Modal from '#lib/components/Modal.svelte';
	import { i18n, t } from '#lib/i18n/index.svelte.ts';
	import { gradientFor, slugify } from '#lib/utils/format.ts';
	import type { Org, OrgSummary } from '#lib/api/types.ts';

	let orgs = $state<OrgSummary[] | null>(null);
	let loadError = $state<string | null>(null);

	let creating = $state(false);
	let name = $state('');
	let slug = $state('');
	let slugEdited = $state(false);
	let formError = $state<string | null>(null);
	let busy = $state(false);

	$effect(() => {
		api.get<OrgSummary[]>('/orgs').then(
			(data) => (orgs = data),
			(e) => (loadError = i18n.error(e))
		);
	});

	$effect(() => {
		if (!slugEdited) slug = slugify(name);
	});

	async function create(e: SubmitEvent) {
		e.preventDefault();
		busy = true;
		formError = null;
		try {
			const org = await api.post<Org>('/orgs', { name, slug });
			await goto(`/orgs/${org.slug}`);
		} catch (err) {
			formError = i18n.error(err);
		} finally {
			busy = false;
		}
	}

	function openCreate() {
		name = '';
		slug = '';
		slugEdited = false;
		formError = null;
		creating = true;
	}

</script>

<div class="mb-8 flex flex-wrap items-end justify-between gap-4">
	<div>
		<h1 class="text-2xl font-semibold tracking-tight">{t('orgs.title')}</h1>
		<p class="mt-1 text-sm text-zinc-500">{t('orgs.subtitle')}</p>
	</div>
	{#if orgs?.length}
		<button class="btn-primary" onclick={openCreate}>+ {t('orgs.new')}</button>
	{/if}
</div>

{#if loadError}
	<p class="alert-error">{loadError}</p>
{:else if orgs === null}
	<div class="grid gap-4 sm:grid-cols-2 lg:grid-cols-3">
		{#each [1, 2, 3] as i (i)}<div class="card h-28 animate-pulse bg-zinc-100"></div>{/each}
	</div>
{:else if orgs.length === 0}
	<EmptyState title={t('orgs.empty')} hint={t('orgs.emptyHint')}>
		{#snippet action()}
			<button class="btn-primary" onclick={openCreate}>+ {t('orgs.new')}</button>
		{/snippet}
	</EmptyState>
{:else}
	<div class="grid gap-4 sm:grid-cols-2 lg:grid-cols-3">
		{#each orgs as org (org.slug)}
			<a href="/orgs/{org.slug}" class="group card p-5 transition hover:-translate-y-0.5 hover:border-zinc-300 hover:shadow-md">
				<div class="flex items-start gap-3">
					<div class="flex size-10 shrink-0 items-center justify-center rounded-lg bg-gradient-to-br text-sm font-semibold text-white {gradientFor(org.slug)}">
						{org.name.slice(0, 1).toUpperCase()}
					</div>
					<div class="min-w-0 flex-1">
						<div class="truncate font-semibold group-hover:text-brand-700">{org.name}</div>
						<div class="truncate font-mono text-xs text-zinc-400">{org.slug}</div>
					</div>
				</div>
				<div class="mt-5 flex items-center justify-between text-xs">
					<span class="text-zinc-500">
						{org.projectCount === 1 ? t('orgs.project') : t('orgs.projects', { count: org.projectCount })}
					</span>
					<span class="rounded-full bg-zinc-100 px-2 py-0.5 font-medium text-zinc-600">{t(`roles.${org.role}` as const)}</span>
				</div>
			</a>
		{/each}
	</div>
{/if}

<Modal bind:open={creating} title={t('orgs.new')} description={t('orgs.subtitle')}>
	<form class="space-y-4" onsubmit={create}>
		<div>
			<label class="label" for="org-name">{t('common.name')}</label>
			<!-- svelte-ignore a11y_autofocus -->
			<input id="org-name" class="input" bind:value={name} placeholder={t('orgs.namePlaceholder')} required autofocus />
		</div>
		<div>
			<label class="label" for="org-slug">{t('common.slug')}</label>
			<input
				id="org-slug"
				class="input font-mono"
				bind:value={slug}
				oninput={() => (slugEdited = true)}
				required
				pattern="[a-z][a-z0-9\-]*[a-z0-9]"
				minlength="2"
				maxlength="30"
			/>
			<p class="hint">{t('common.slugHint')}</p>
		</div>
		{#if formError}<p class="alert-error">{formError}</p>{/if}
		<div class="flex justify-end gap-2 pt-2">
			<button type="button" class="btn-secondary" onclick={() => (creating = false)}>{t('common.cancel')}</button>
			<button class="btn-primary" disabled={busy}>{t('common.create')}</button>
		</div>
	</form>
</Modal>
