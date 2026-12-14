<script lang="ts">
	import './layout.css';
	import favicon from '#lib/assets/favicon.svg';
	import { onMount } from 'svelte';
	import { goto } from '$app/navigation';
	import { page } from '$app/state';
	import Logo from '#lib/components/Logo.svelte';
	import Preferences from '#lib/components/Preferences.svelte';
	import { i18n, t } from '#lib/i18n/index.svelte.ts';
	import { session } from '#lib/stores/session.svelte.ts';
	import type { LayoutProps } from './$types';

	let { children }: LayoutProps = $props();
	let error = $state<string | null>(null);
	let menuOpen = $state(false);

	onMount(() => {
		document.documentElement.lang = i18n.locale;
		session.refresh().catch((e) => (error = i18n.error(e)));
	});

	// Protección de rutas: sin sesión → /login; con sesión, /login → inicio.
	// Las invitaciones (/invite/…) son públicas: se abren con o sin sesión.
	const onLogin = $derived(page.url.pathname === '/login');
	const standalone = $derived(onLogin || page.url.pathname.startsWith('/invite/'));
	$effect(() => {
		if (!session.loaded) return;
		if (!session.user && !standalone) goto('/login');
		else if (session.user && onLogin) goto('/');
	});

	// Migas de pan a partir de la URL: /orgs/<org>/<project>/<app>
	const crumbs = $derived.by(() => {
		const { org, project, app } = page.params as Record<string, string | undefined>;
		const items: { label: string; href: string }[] = [];
		if (org) items.push({ label: org, href: `/orgs/${org}` });
		if (org && project) items.push({ label: project, href: `/orgs/${org}/${project}` });
		if (org && project && app) items.push({ label: app, href: `/orgs/${org}/${project}/${app}` });
		return items;
	});

	const initials = $derived(
		(session.user?.name ?? '')
			.split(/\s+/)
			.map((w) => w[0])
			.join('')
			.slice(0, 2)
			.toUpperCase()
	);
</script>

<svelte:head>
	<link rel="icon" href={favicon} />
	<title>paas</title>
</svelte:head>

<svelte:window onclick={() => (menuOpen = false)} />

{#if error}
	<div class="mx-auto mt-20 max-w-md alert-error">{error}</div>
{:else if !session.loaded || (!session.user && !standalone)}
	<div class="flex min-h-screen items-center justify-center text-sm text-zinc-500">{t('common.loading')}</div>
{:else if standalone}
	<!-- Login e invitaciones: sin barra superior, pero con idioma y tema. -->
	<div class="fixed top-4 right-4 z-30"><Preferences /></div>
	{@render children()}
{:else}
	<header class="sticky top-0 z-20 border-b border-zinc-200 bg-surface/85 backdrop-blur">
		<div class="mx-auto flex h-14 max-w-6xl items-center gap-4 px-6">
			<a href="/" class="shrink-0"><Logo /></a>

			<nav class="flex min-w-0 items-center gap-1 text-sm" aria-label="breadcrumb">
				{#each crumbs as crumb, i (crumb.href)}
					<svg class="size-4 shrink-0 text-zinc-300" viewBox="0 0 20 20" fill="currentColor">
						<path d="M7.05 4.05a.75.75 0 0 1 1.06 0l5.25 5.25a1 1 0 0 1 0 1.4l-5.25 5.25a.75.75 0 1 1-1.06-1.06L11.94 10 7.05 5.11a.75.75 0 0 1 0-1.06Z" />
					</svg>
					<a
						href={crumb.href}
						class="truncate rounded-md px-1.5 py-1 font-medium hover:bg-zinc-100
							{i === crumbs.length - 1 ? 'text-zinc-900' : 'text-zinc-500'}"
					>
						{crumb.label}
					</a>
				{/each}
			</nav>

			<div class="ml-auto flex items-center gap-2">
				{#if session.user?.isAdmin}
					<a href="/admin/users" class="btn-ghost hidden sm:inline-flex">{t('nav.users')}</a>
				{/if}

				<div class="hidden sm:block"><Preferences /></div>

				<div class="relative">
					<button
						class="flex size-8 items-center justify-center rounded-full bg-brand-100 text-xs font-semibold text-brand-700 ring-brand-500/30 hover:ring-4"
						onclick={(e) => {
							e.stopPropagation();
							menuOpen = !menuOpen;
						}}
						aria-label={session.user?.name}
					>
						{initials}
					</button>
					{#if menuOpen}
						<div class="absolute right-0 mt-2 w-56 card p-1 shadow-lg">
							<div class="border-b border-zinc-100 px-3 py-2">
								<div class="truncate text-sm font-medium">{session.user?.name}</div>
								<div class="truncate text-xs text-zinc-500">{session.user?.email}</div>
							</div>
							{#if session.user?.isAdmin}
								<a href="/admin/users" class="block rounded-md px-3 py-2 text-sm hover:bg-zinc-50 sm:hidden">{t('nav.users')}</a>
							{/if}
							<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
							<div class="px-3 py-2 sm:hidden" onclick={(e) => e.stopPropagation()}><Preferences /></div>
							<button
								class="w-full rounded-md px-3 py-2 text-left text-sm text-zinc-700 hover:bg-zinc-50"
								onclick={() => session.logout()}
							>
								{t('nav.logout')}
							</button>
						</div>
					{/if}
				</div>
			</div>
		</div>
	</header>

	<main class="mx-auto max-w-6xl px-6 py-8">
		{@render children()}
	</main>
{/if}
