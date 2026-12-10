<script lang="ts">
	import { goto } from '$app/navigation';
	import { page } from '$app/state';
	import { api } from '#lib/api/client.ts';
	import Logo from '#lib/components/Logo.svelte';
	import { i18n, t } from '#lib/i18n/index.svelte.ts';
	import { session } from '#lib/stores/session.svelte.ts';
	import type { User } from '#lib/api/types.ts';

	let name = $state('');
	let email = $state('');
	let password = $state('');
	// Errores que devuelve el login con OIDC (/login?error=…).
	const oidcErrors = ['oidc', 'oidc_cancelled', 'oidc_no_account'] as const;
	const fromUrl = page.url.searchParams.get('error');
	let error = $state<string | null>(
		oidcErrors.find((e) => e === fromUrl) ? t(`auth.error.${fromUrl as (typeof oidcErrors)[number]}` as const) : null
	);
	let busy = $state(false);

	const setup = $derived(session.needsSetup);

	async function submit(e: SubmitEvent) {
		e.preventDefault();
		busy = true;
		error = null;
		try {
			session.user = setup
				? await api.post<User>('/auth/setup', { name, email, password })
				: await api.post<User>('/auth/login', { email, password });
			session.needsSetup = false;
			await goto('/');
		} catch (err) {
			error = i18n.error(err);
		} finally {
			busy = false;
		}
	}
</script>

<div class="flex min-h-screen">
	<!-- Panel de marca -->
	<div class="relative hidden w-[44%] overflow-hidden bg-zinc-950 p-12 lg:flex lg:flex-col">
		<div
			class="absolute inset-0 opacity-40"
			style="background: radial-gradient(60% 50% at 20% 10%, oklch(0.53 0.22 285 / .55), transparent),
				radial-gradient(50% 40% at 90% 90%, oklch(0.6 0.15 200 / .35), transparent)"
		></div>
		<div class="relative">
			<span class="inline-flex items-center gap-2 text-base font-semibold text-white">
				<span class="flex size-7 items-center justify-center rounded-lg bg-white/10 ring-1 ring-white/20">
					<svg class="size-4" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2">
						<path stroke-linecap="round" stroke-linejoin="round" d="m12 3 8.5 4.5L12 12 3.5 7.5 12 3Z" />
						<path stroke-linecap="round" stroke-linejoin="round" d="m3.5 12 8.5 4.5 8.5-4.5" opacity=".75" />
						<path stroke-linecap="round" stroke-linejoin="round" d="m3.5 16.5 8.5 4.5 8.5-4.5" opacity=".5" />
					</svg>
				</span>
				paas
			</span>
		</div>
		<div class="relative mt-auto">
			<p class="max-w-sm text-3xl leading-tight font-semibold text-white">{t('app.tagline')}</p>
			<div class="mt-8 space-y-2 font-mono text-xs text-zinc-400">
				<p><span class="text-emerald-400">✓</span> image <span class="text-zinc-200">ghcr.io/acme/web:latest</span></p>
				<p><span class="text-emerald-400">✓</span> replicas <span class="text-zinc-200">2/2</span></p>
				<p><span class="text-emerald-400">✓</span> url <span class="text-zinc-200">https://web-acme-shop.example.com</span></p>
			</div>
		</div>
	</div>

	<!-- Formulario -->
	<div class="flex flex-1 items-center justify-center px-6">
		<form class="w-full max-w-sm" onsubmit={submit}>
			<div class="mb-8 lg:hidden"><Logo size="lg" /></div>
			<h1 class="text-2xl font-semibold tracking-tight">{setup ? t('auth.setupTitle') : t('auth.loginTitle')}</h1>
			<p class="mt-1.5 text-sm text-zinc-500">{setup ? t('auth.setupSubtitle') : t('auth.loginSubtitle')}</p>

			<div class="mt-8 space-y-4">
				{#if setup}
					<div>
						<label class="label" for="name">{t('common.name')}</label>
						<input id="name" class="input" bind:value={name} required autocomplete="name" />
					</div>
				{/if}
				<div>
					<label class="label" for="email">{t('common.email')}</label>
					<input id="email" type="email" class="input" bind:value={email} required autocomplete="email" />
				</div>
				<div>
					<label class="label" for="password">{t('common.password')}</label>
					<input
						id="password"
						type="password"
						class="input"
						bind:value={password}
						required
						minlength={setup ? 8 : undefined}
						autocomplete={setup ? 'new-password' : 'current-password'}
					/>
					{#if setup}<p class="hint">{t('auth.passwordHint')}</p>{/if}
				</div>

				{#if error}<p class="alert-error">{error}</p>{/if}

				<button class="btn-primary w-full py-2.5" disabled={busy}>
					{setup ? t('auth.setup') : t('auth.login')}
				</button>

				{#if session.oidc && !setup}
					<div class="flex items-center gap-3 text-xs text-zinc-400">
						<span class="h-px flex-1 bg-zinc-200"></span>{t('auth.or')}<span class="h-px flex-1 bg-zinc-200"></span>
					</div>
					<a class="btn-secondary w-full py-2.5" href="/api/v1/auth/oidc/login">{t('auth.oidc', { name: session.oidc })}</a>
				{/if}
			</div>

			<div class="mt-8 flex justify-center gap-3 text-xs text-zinc-400">
				{#each ['es', 'en'] as const as locale (locale)}
					<button
						type="button"
						class="uppercase hover:text-zinc-700 {i18n.locale === locale ? 'font-semibold text-zinc-700' : ''}"
						onclick={() => i18n.set(locale)}>{locale}</button
					>
				{/each}
			</div>
		</form>
	</div>
</div>
