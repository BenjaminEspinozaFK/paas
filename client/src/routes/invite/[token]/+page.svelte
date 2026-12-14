<script lang="ts">
	import { goto } from '$app/navigation';
	import { page } from '$app/state';
	import { api } from '#lib/api/client.ts';
	import type { InvitePreview, User } from '#lib/api/types.ts';
	import Logo from '#lib/components/Logo.svelte';
	import { i18n, t } from '#lib/i18n/index.svelte.ts';
	import { session } from '#lib/stores/session.svelte.ts';

	const token = $derived(page.params.token as string);

	let preview = $state<InvitePreview | null>(null);
	let invalid = $state(false);
	let mode = $state<'new' | 'login'>('new');
	let name = $state('');
	let email = $state('');
	let password = $state('');
	let error = $state<string | null>(null);
	let busy = $state(false);

	$effect(() => {
		api.get<InvitePreview>(`/invites/${token}`).then(
			(p) => (preview = p),
			() => (invalid = true)
		);
	});

	async function run(action: () => Promise<{ org: string }>) {
		busy = true;
		error = null;
		try {
			const { org } = await action();
			await session.refresh();
			await goto(`/orgs/${org}`);
		} catch (err) {
			error = i18n.error(err);
		} finally {
			busy = false;
		}
	}

	const accept = () => run(() => api.post<{ org: string }>(`/invites/${token}/accept`));

	function submit(e: SubmitEvent) {
		e.preventDefault();
		if (mode === 'new') {
			run(() => api.post<{ org: string }>(`/invites/${token}/register`, { name, email, password }));
		} else {
			run(async () => {
				await api.post<User>('/auth/login', { email, password });
				return api.post<{ org: string }>(`/invites/${token}/accept`);
			});
		}
	}
</script>

<svelte:head><title>{preview ? t('inv.pageTitle', { org: preview.orgName }) : 'paas'}</title></svelte:head>

<div class="flex min-h-screen items-center justify-center bg-zinc-50 px-6 py-12">
	<div class="w-full max-w-md">
		<div class="mb-8 flex justify-center"><Logo size="lg" /></div>

		{#if invalid}
			<div class="card p-8 text-center">
				<h1 class="text-lg font-semibold">{t('inv.invalid')}</h1>
				<p class="mt-2 text-sm text-zinc-500">{t('inv.invalidHint')}</p>
			</div>
		{:else if !preview || !session.loaded}
			<div class="card h-60 animate-pulse bg-zinc-100"></div>
		{:else}
			<div class="card p-8">
				<h1 class="text-xl font-semibold tracking-tight">{t('inv.pageTitle', { org: preview.orgName })}</h1>
				<p class="mt-1 text-sm text-zinc-500">{t('inv.pageRole', { role: t(`roles.${preview.role}` as const) })}</p>

				{#if session.user}
					<p class="mt-6 text-sm text-zinc-600">{t('inv.joinAs', { name: session.user.name })}</p>
					<button class="btn-primary mt-3 w-full py-2.5" disabled={busy} onclick={accept}>
						{t('inv.join', { org: preview.orgName })}
					</button>
					<button class="mt-3 w-full text-center text-xs text-zinc-500 hover:underline" onclick={() => session.logout()}>
						{t('inv.notYou')}
					</button>
				{:else}
					{#if session.oidc}
						<a class="btn-secondary mt-6 w-full py-2.5" href="/api/v1/auth/oidc/login?invite={encodeURIComponent(token)}">
							{t('auth.oidcJoin', { name: session.oidc })}
						</a>
						<div class="my-5 flex items-center gap-3 text-xs text-zinc-400">
							<span class="h-px flex-1 bg-zinc-200"></span>{t('auth.or')}<span class="h-px flex-1 bg-zinc-200"></span>
						</div>
					{/if}

					<div class="mb-4 flex rounded-lg border border-zinc-200 p-1 text-sm {session.oidc ? '' : 'mt-6'}" role="tablist">
						{#each [['new', t('inv.newAccount')], ['login', t('inv.haveAccount')]] as const as [key, label] (key)}
							<button
								type="button"
								role="tab"
								aria-selected={mode === key}
								class="flex-1 rounded-md px-3 py-1.5 font-medium transition {mode === key ? 'bg-zinc-900 text-zinc-50' : 'text-zinc-600 hover:text-zinc-900'}"
								onclick={() => (mode = key)}>{label}</button
							>
						{/each}
					</div>

					<form class="space-y-4" onsubmit={submit}>
						{#if mode === 'new'}
							<div>
								<label class="label" for="inv-name">{t('common.name')}</label>
								<input id="inv-name" class="input" bind:value={name} required autocomplete="name" />
							</div>
						{/if}
						<div>
							<label class="label" for="inv-email">{t('common.email')}</label>
							<input id="inv-email" type="email" class="input" bind:value={email} required autocomplete="email" />
						</div>
						<div>
							<label class="label" for="inv-password">{t('common.password')}</label>
							<input
								id="inv-password"
								type="password"
								class="input"
								bind:value={password}
								required
								minlength={mode === 'new' ? 8 : undefined}
								autocomplete={mode === 'new' ? 'new-password' : 'current-password'}
							/>
							{#if mode === 'new'}<p class="hint">{t('auth.passwordHint')}</p>{/if}
						</div>
						{#if error}<p class="alert-error">{error}</p>{/if}
						<button class="btn-primary w-full py-2.5" disabled={busy}>
							{mode === 'new' ? t('inv.createAndJoin') : t('inv.loginAndJoin')}
						</button>
					</form>
				{/if}
				{#if session.user && error}<p class="mt-3 alert-error">{error}</p>{/if}
			</div>
		{/if}
	</div>
</div>
