<script lang="ts">
	import { i18n, LOCALES, t } from '#lib/i18n/index.svelte.ts';
	import { theme, THEMES, type ThemeChoice } from '#lib/stores/theme.svelte.ts';

	// Íconos (Heroicons): sol, luna, pantalla.
	const icons: Record<ThemeChoice, string> = {
		light: 'M12 3v2.25m6.364.386-1.591 1.591M21 12h-2.25m-.386 6.364-1.591-1.591M12 18.75V21m-4.773-4.227-1.591 1.591M5.25 12H3m4.227-4.773L5.636 5.636M15.75 12a3.75 3.75 0 1 1-7.5 0 3.75 3.75 0 0 1 7.5 0Z',
		dark: 'M21.752 15.002A9.72 9.72 0 0 1 18 15.75c-5.385 0-9.75-4.365-9.75-9.75 0-1.33.266-2.597.748-3.752A9.753 9.753 0 0 0 3 11.25C3 16.635 7.365 21 12.75 21a9.753 9.753 0 0 0 9.002-5.998Z',
		system: 'M9 17.25v1.007a3 3 0 0 1-.879 2.122L7.5 21h9l-.621-.621A3 3 0 0 1 15 18.257V17.25m6-12V15a2.25 2.25 0 0 1-2.25 2.25H5.25A2.25 2.25 0 0 1 3 15V5.25m18 0A2.25 2.25 0 0 0 18.75 3H5.25A2.25 2.25 0 0 0 3 5.25m18 0V12a2.25 2.25 0 0 1-2.25 2.25H5.25A2.25 2.25 0 0 1 3 12V5.25'
	};
	const pill = (active: boolean) =>
		active ? 'bg-zinc-900 text-zinc-50' : 'text-zinc-500 hover:text-zinc-900';
</script>

<div class="flex items-center gap-2">
	<div class="flex rounded-lg border border-zinc-200 p-0.5" role="group" aria-label={t('theme.label')}>
		{#each THEMES as choice (choice)}
			<button
				class="rounded-md p-1 transition {pill(theme.choice === choice)}"
				onclick={() => theme.set(choice)}
				title={t(`theme.${choice}` as const)}
				aria-label={t(`theme.${choice}` as const)}
				aria-pressed={theme.choice === choice}
			>
				<svg class="size-4" fill="none" viewBox="0 0 24 24" stroke-width="1.6" stroke="currentColor">
					<path stroke-linecap="round" stroke-linejoin="round" d={icons[choice]} />
				</svg>
			</button>
		{/each}
	</div>
	<div class="flex rounded-lg border border-zinc-200 p-0.5 text-xs" role="group" aria-label={t('nav.language')}>
		{#each LOCALES as locale (locale)}
			<button
				class="rounded-md px-2 py-1 font-medium uppercase transition {pill(i18n.locale === locale)}"
				onclick={() => i18n.set(locale)}
				aria-pressed={i18n.locale === locale}
			>
				{locale}
			</button>
		{/each}
	</div>
</div>
