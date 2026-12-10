<script lang="ts">
	import { api } from '#lib/api/client.ts';
	import type { CreatedInvite, Invite, Role } from '#lib/api/types.ts';
	import { i18n, t } from '#lib/i18n/index.svelte.ts';

	let { org, roles }: { org: string; roles: Role[] } = $props();

	let invites = $state<Invite[]>([]);
	let role = $state<Role>('developer');
	let days = $state(7);
	let maxUses = $state<number | null>(null);
	let created = $state<CreatedInvite | null>(null);
	let copied = $state(false);
	let error = $state<string | null>(null);

	const load = () => api.get<Invite[]>(`/orgs/${org}/invites`).then((list) => (invites = list));
	$effect(() => {
		load();
	});

	const link = (token: string) => `${location.origin}/invite/${token}`;

	async function create(e: SubmitEvent) {
		e.preventDefault();
		error = null;
		copied = false;
		try {
			created = await api.post<CreatedInvite>(`/orgs/${org}/invites`, {
				role,
				expiresInDays: days,
				maxUses
			});
			await load();
		} catch (err) {
			error = i18n.error(err);
		}
	}

	async function copy() {
		if (!created) return;
		await navigator.clipboard.writeText(link(created.token));
		copied = true;
	}

	async function revoke(invite: Invite) {
		error = null;
		try {
			await api.del(`/orgs/${org}/invites/${invite.id}`);
			if (created?.id === invite.id) created = null;
			await load();
		} catch (err) {
			error = i18n.error(err);
		}
	}
</script>

<form class="card space-y-3 p-4" onsubmit={create}>
	<h3 class="font-semibold">{t('inv.title')}</h3>
	<p class="text-xs text-zinc-500">{t('inv.hint')}</p>
	<select class="input" bind:value={role} aria-label={t('common.role')}>
		{#each roles as r (r)}<option value={r}>{t(`roles.${r}` as const)}</option>{/each}
	</select>
	<div class="grid grid-cols-2 gap-2">
		<label class="text-xs text-zinc-600">
			{t('inv.expires')}
			<select class="input mt-1" bind:value={days}>
				<option value={1}>{t('inv.day')}</option>
				{#each [7, 30] as d (d)}<option value={d}>{t('inv.days', { count: d })}</option>{/each}
			</select>
		</label>
		<label class="text-xs text-zinc-600">
			{t('inv.uses')}
			<select class="input mt-1" bind:value={maxUses}>
				<option value={1}>{t('inv.oneUse')}</option>
				{#each [10, 50] as n (n)}<option value={n}>{t('inv.nUses', { count: n })}</option>{/each}
				<option value={null}>{t('inv.unlimited')}</option>
			</select>
		</label>
	</div>
	<button class="btn-secondary w-full">{t('inv.create')}</button>

	{#if created}
		<div class="rounded-lg border border-emerald-200 bg-emerald-50 p-3">
			<p class="text-xs text-emerald-800">{t('inv.created')}</p>
			<input class="input mt-2 font-mono text-[11px]" readonly value={link(created.token)} onfocus={(e) => e.currentTarget.select()} />
			<button type="button" class="btn-primary mt-2 w-full py-1.5" onclick={copy}>{copied ? t('inv.copied') : t('inv.copy')}</button>
		</div>
	{/if}
	{#if error}<p class="alert-error">{error}</p>{/if}

	<div class="border-t border-zinc-100 pt-3">
		<div class="mb-2 text-xs font-medium text-zinc-700">{t('inv.active')}</div>
		{#each invites as invite (invite.id)}
			<div class="flex items-center justify-between gap-2 py-1 text-xs">
				<span class="min-w-0 truncate text-zinc-600">
					<span class="font-medium text-zinc-800">{t(`roles.${invite.role}` as const)}</span>
					· {invite.maxUses === null
						? t('inv.usageUnlimited', { uses: invite.uses })
						: t('inv.usage', { uses: invite.uses, max: invite.maxUses })}
					· {t('inv.expiresIn', { when: i18n.ago(invite.expiresAt) })}
				</span>
				<button type="button" class="shrink-0 text-red-600 hover:underline" onclick={() => revoke(invite)}>{t('inv.revoke')}</button>
			</div>
		{:else}
			<p class="text-xs text-zinc-400">{t('inv.none')}</p>
		{/each}
	</div>
</form>
