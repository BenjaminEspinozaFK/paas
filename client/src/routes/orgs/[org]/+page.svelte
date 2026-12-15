<script lang="ts">
	import { goto } from '$app/navigation';
	import { page } from '$app/state';
	import { api } from '#lib/api/client.ts';
	import EmptyState from '#lib/components/EmptyState.svelte';
	import Expiry from '#lib/components/Expiry.svelte';
	import InvitesPanel from '#lib/components/InvitesPanel.svelte';
	import Modal from '#lib/components/Modal.svelte';
	import { gradientFor, slugify } from '#lib/utils/format.ts';
	import { i18n, t } from '#lib/i18n/index.svelte.ts';
	import { session } from '#lib/stores/session.svelte.ts';
	import { can, effectiveExpiry, ROLES, type Member, type Org, type Project, type Role } from '#lib/api/types.ts';

	const slug = $derived(page.params.org as string);

	let org = $state<Org | null>(null);
	let projects = $state<Project[] | null>(null);
	let members = $state<Member[]>([]);
	let loadError = $state<string | null>(null);
	let tab = $state<'projects' | 'members'>('projects');

	async function load(orgSlug: string) {
		loadError = null;
		try {
			[org, projects, members] = await Promise.all([
				api.get<Org>(`/orgs/${orgSlug}`),
				api.get<Project[]>(`/orgs/${orgSlug}/projects`),
				api.get<Member[]>(`/orgs/${orgSlug}/members`)
			]);
		} catch (e) {
			loadError = i18n.error(e);
		}
	}

	$effect(() => {
		load(slug);
	});

	const isAdmin = $derived(can(org?.role, 'admin'));
	const isOwner = $derived(can(org?.role, 'owner'));
	const isPast = (at: string | null) => !!at && Date.parse(at) <= Date.now();
	/** En una organización vencida no se crean proyectos nuevos. */
	const canCreate = $derived(isAdmin && !isPast(org?.expiresAt ?? null));

	// ---- Fecha de término (solo owners: define la vida de toda la organización) ----
	let expiry = $state<Expiry | null>(null);

	async function saveExpiry(expiresAt: string | null) {
		org = await api.put<Org>(`/orgs/${slug}/expiration`, { expiresAt });
	}

	// ---- Nuevo proyecto ----
	let creating = $state(false);
	let pName = $state('');
	let pSlug = $state('');
	let pSlugEdited = $state(false);
	let pError = $state<string | null>(null);
	let busy = $state(false);

	$effect(() => {
		if (!pSlugEdited) pSlug = slugify(pName);
	});

	function openCreate() {
		pName = '';
		pSlug = '';
		pSlugEdited = false;
		pError = null;
		creating = true;
	}

	async function createProject(e: SubmitEvent) {
		e.preventDefault();
		busy = true;
		pError = null;
		try {
			const p = await api.post<Project>(`/orgs/${slug}/projects`, { name: pName, slug: pSlug });
			await goto(`/orgs/${slug}/${p.slug}`);
		} catch (err) {
			pError = i18n.error(err);
		} finally {
			busy = false;
		}
	}

	// ---- Miembros ----
	let mEmail = $state('');
	let mRole = $state<Role>('developer');
	let mError = $state<string | null>(null);

	async function addMember(e: SubmitEvent) {
		e.preventDefault();
		mError = null;
		try {
			await api.put(`/orgs/${slug}/members`, { email: mEmail, role: mRole });
			mEmail = '';
			members = await api.get<Member[]>(`/orgs/${slug}/members`);
		} catch (err) {
			mError = i18n.error(err);
		}
	}

	async function changeRole(member: Member, role: Role) {
		mError = null;
		try {
			await api.put(`/orgs/${slug}/members`, { email: member.email, role });
		} catch (err) {
			mError = i18n.error(err);
		}
		members = await api.get<Member[]>(`/orgs/${slug}/members`);
	}

	async function removeMember(member: Member) {
		mError = null;
		try {
			await api.del(`/orgs/${slug}/members/${member.userId}`);
			members = members.filter((m) => m.userId !== member.userId);
		} catch (err) {
			mError = i18n.error(err);
		}
	}

	// Un admin no puede asignar ni tocar owners; un owner sí.
	const assignable = $derived(ROLES.filter((r) => r !== 'owner' || org?.role === 'owner'));
</script>

{#if loadError}
	<p class="alert-error">{loadError}</p>
{:else if org && projects}
	<div class="mb-6 flex flex-wrap items-center gap-4">
		<div class="flex size-12 items-center justify-center rounded-xl bg-gradient-to-br text-lg font-semibold text-white shadow-sm {gradientFor(org.slug)}">
			{org.name.slice(0, 1).toUpperCase()}
		</div>
		<div class="min-w-0 flex-1">
			<h1 class="truncate text-2xl font-semibold tracking-tight">{org.name}</h1>
			<p class="text-sm text-zinc-500">
				<span class="font-mono">{org.slug}</span> · {t(`roles.${org.role}` as const)}
			</p>
		</div>
		{#if isOwner && !org.expiresAt}
			<button class="btn-ghost text-zinc-500" onclick={() => expiry?.edit()}>{t('expiry.set')}</button>
		{/if}
		{#if canCreate && tab === 'projects' && projects.length > 0}
			<button class="btn-primary" onclick={openCreate}>+ {t('org.newProject')}</button>
		{/if}
	</div>

	<Expiry bind:this={expiry} kind="org" own={org.expiresAt} canEdit={isOwner} save={saveExpiry} />

	<div class="mb-6 flex gap-6 border-b border-zinc-200 text-sm">
		{#each [['projects', t('org.projects'), projects.length], ['members', t('org.members'), members.length]] as const as [key, label, count] (key)}
			<button
				class="-mb-px flex items-center gap-2 border-b-2 pb-3 font-medium transition
					{tab === key ? 'border-brand-600 text-zinc-900' : 'border-transparent text-zinc-500 hover:text-zinc-800'}"
				onclick={() => (tab = key)}
			>
				{label}
				<span class="rounded-full bg-zinc-100 px-1.5 text-xs text-zinc-600">{count}</span>
			</button>
		{/each}
	</div>

	{#if tab === 'projects'}
		{#if projects.length === 0}
			<EmptyState title={t('org.noProjects')} hint={isAdmin ? t('org.noProjectsHint') : t('org.noProjectsViewer')}>
				{#snippet icon()}
					<svg class="size-6" fill="none" viewBox="0 0 24 24" stroke-width="1.6" stroke="currentColor">
						<path stroke-linecap="round" stroke-linejoin="round" d="M2.25 12.75V12A2.25 2.25 0 0 1 4.5 9.75h15A2.25 2.25 0 0 1 21.75 12v.75m-8.69-6.44-2.12-2.12a1.5 1.5 0 0 0-1.061-.44H4.5A2.25 2.25 0 0 0 2.25 6v12a2.25 2.25 0 0 0 2.25 2.25h15A2.25 2.25 0 0 0 21.75 18V9a2.25 2.25 0 0 0-2.25-2.25h-5.379a1.5 1.5 0 0 1-1.06-.44Z" />
					</svg>
				{/snippet}
				{#snippet action()}
					{#if canCreate}<button class="btn-primary" onclick={openCreate}>+ {t('org.newProject')}</button>{/if}
				{/snippet}
			</EmptyState>
		{:else}
			<div class="grid gap-4 sm:grid-cols-2 lg:grid-cols-3">
				{#each projects as project (project.slug)}
					<a href="/orgs/{org.slug}/{project.slug}" class="group card p-5 transition hover:-translate-y-0.5 hover:border-zinc-300 hover:shadow-md">
						<div class="flex items-center gap-2">
							<svg class="size-5 text-zinc-400 group-hover:text-brand-600" fill="none" viewBox="0 0 24 24" stroke-width="1.6" stroke="currentColor">
								<path stroke-linecap="round" stroke-linejoin="round" d="m21 7.5-9-5.25L3 7.5m18 0-9 5.25m9-5.25v9l-9 5.25M3 7.5l9 5.25M3 7.5v9l9 5.25m0-9v9" />
							</svg>
							<span class="truncate font-semibold group-hover:text-brand-700">{project.name}</span>
							{#if isPast(effectiveExpiry(project.expiresAt, org.expiresAt))}
								<span class="ml-auto rounded-full bg-orange-50 px-2 py-0.5 text-xs font-medium text-orange-700 ring-1 ring-orange-600/20 ring-inset">{t('expiry.badge')}</span>
							{/if}
						</div>
						<div class="mt-4 space-y-1 text-xs text-zinc-500">
							<div class="truncate font-mono">{t('org.namespace', { ns: project.namespace })}</div>
							<div>{t('common.created', { when: i18n.ago(project.createdAt) })}</div>
						</div>
					</a>
				{/each}
			</div>
		{/if}
	{:else}
		<div class="grid gap-6 lg:grid-cols-[1fr_320px]">
			<div class="card divide-y divide-zinc-100">
				{#each members as member (member.userId)}
					<div class="flex items-center gap-3 px-4 py-3">
						<div class="flex size-9 shrink-0 items-center justify-center rounded-full bg-gradient-to-br text-xs font-semibold text-white {gradientFor(member.email)}">
							{member.name.slice(0, 1).toUpperCase()}
						</div>
						<div class="min-w-0 flex-1">
							<div class="truncate text-sm font-medium">
								{member.name}
								{#if member.userId === session.user?.id}<span class="text-zinc-400">({t('org.you')})</span>{/if}
							</div>
							<div class="truncate text-xs text-zinc-500">{member.email}</div>
						</div>
						{#if isAdmin && (member.role !== 'owner' || org.role === 'owner')}
							<select
								class="input w-auto py-1.5 text-xs"
								value={member.role}
								onchange={(e) => changeRole(member, e.currentTarget.value as Role)}
							>
								{#each assignable as role (role)}<option value={role}>{t(`roles.${role}` as const)}</option>{/each}
							</select>
							<button class="btn-ghost px-2 text-zinc-400 hover:text-red-600" aria-label={t('common.remove')} onclick={() => removeMember(member)}>
								<svg class="size-4" fill="none" viewBox="0 0 24 24" stroke-width="1.8" stroke="currentColor">
									<path stroke-linecap="round" stroke-linejoin="round" d="M6 18 18 6M6 6l12 12" />
								</svg>
							</button>
						{:else}
							<span class="rounded-full bg-zinc-100 px-2 py-0.5 text-xs font-medium text-zinc-600">{t(`roles.${member.role}` as const)}</span>
						{/if}
					</div>
				{/each}
			</div>

			<div class="space-y-4">
				{#if isAdmin}
					<form class="card space-y-3 p-4" onsubmit={addMember}>
						<h3 class="font-semibold">{t('org.addMember')}</h3>
						<p class="text-xs text-zinc-500">{t('org.addMemberHint')}</p>
						<input class="input" type="email" placeholder={t('common.email')} bind:value={mEmail} required />
						<select class="input" bind:value={mRole}>
							{#each assignable as role (role)}<option value={role}>{t(`roles.${role}` as const)}</option>{/each}
						</select>
						<button class="btn-primary w-full">{t('common.add')}</button>
					</form>
				{/if}
				{#if isAdmin}
					<InvitesPanel org={slug} roles={assignable} />
				{/if}
				{#if mError}<p class="alert-error">{mError}</p>{/if}
				<div class="card p-4 text-xs">
					{#each ROLES as role (role)}
						<div class="flex justify-between gap-3 py-1">
							<span class="font-medium text-zinc-700">{t(`roles.${role}` as const)}</span>
							<span class="text-right text-zinc-500">{t(`roles.${role}.hint` as const)}</span>
						</div>
					{/each}
				</div>
			</div>
		</div>
	{/if}
{:else}
	<div class="h-40 animate-pulse rounded-xl bg-zinc-100"></div>
{/if}

<Modal bind:open={creating} title={t('org.newProject')} description={t('org.noProjectsHint')}>
	<form class="space-y-4" onsubmit={createProject}>
		<div>
			<label class="label" for="p-name">{t('common.name')}</label>
			<!-- svelte-ignore a11y_autofocus -->
			<input id="p-name" class="input" bind:value={pName} placeholder={t('org.projectNamePlaceholder')} required autofocus />
		</div>
		<div>
			<label class="label" for="p-slug">{t('common.slug')}</label>
			<input
				id="p-slug"
				class="input font-mono"
				bind:value={pSlug}
				oninput={() => (pSlugEdited = true)}
				required
				minlength="2"
				maxlength="30"
			/>
			<p class="hint">
				{t('common.slugHint')}
				<span class="font-mono text-zinc-400">→ {t('org.namespace', { ns: `${slug}-${pSlug || '…'}` })}</span>
			</p>
		</div>
		{#if pError}<p class="alert-error">{pError}</p>{/if}
		<div class="flex justify-end gap-2 pt-2">
			<button type="button" class="btn-secondary" onclick={() => (creating = false)}>{t('common.cancel')}</button>
			<button class="btn-primary" disabled={busy}>{t('common.create')}</button>
		</div>
	</form>
</Modal>
