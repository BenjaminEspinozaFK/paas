<script lang="ts">
	import { t } from '#lib/i18n/index.svelte.ts';
	import { parseDotenv } from '#lib/utils/dotenv.ts';
	import type { EnvVar } from '#lib/api/types.ts';

	let {
		env = $bindable([]),
		disabled = false,
		savedSecrets = new Set<string>(),
		provided = []
	}: {
		env: EnvVar[];
		disabled?: boolean;
		/** Variables secretas que ya tienen un valor guardado (vacío = no cambiar). */
		savedSecrets?: Set<string>;
		/** Variables que pone la plataforma antes que estas (p. ej. las de la base conectada). */
		provided?: readonly string[];
	} = $props();

	/**
	 * Referencias `$(NOMBRE)` en un valor. Kubernetes las reemplaza por el valor
	 * de otra variable, pero solo en variables normales (no secretas) y solo si
	 * esa variable está definida antes en la lista.
	 */
	function references(value: string) {
		return [...value.matchAll(/\$\(([A-Za-z_][A-Za-z0-9_]*)\)/g)].map((m) => m[1]);
	}

	/** Problema de las referencias de la variable `i`, si hay uno. */
	function referenceProblem(i: number): { kind: 'secret' } | { kind: 'unknown'; names: string } | null {
		const variable = env[i];
		const refs = references(variable.value);
		if (refs.length === 0) return null;
		if (variable.secret) return { kind: 'secret' };
		const known = new Set([...provided, ...env.slice(0, i).map((v) => v.name.trim())]);
		const missing = refs.filter((r) => !known.has(r));
		return missing.length ? { kind: 'unknown', names: missing.join(', ') } : null;
	}

	let pasting = $state(false);
	let pasted = $state('');

	function importDotenv() {
		const incoming = parseDotenv(pasted);
		// Las claves repetidas se reemplazan por el valor pegado.
		const names = new Set(incoming.map((v) => v.name));
		env = [...env.filter((v) => !names.has(v.name)), ...incoming];
		pasted = '';
		pasting = false;
	}

	function placeholder(variable: EnvVar) {
		if (variable.secret && savedSecrets.has(variable.name)) return t('app.envSecretKeep');
		return t('app.envValue');
	}
</script>

<div class="space-y-2">
	{#each env as variable, i (i)}
		<div class="flex gap-2">
			<input
				class="input w-2/5 font-mono text-xs"
				placeholder={t('app.envKey')}
				bind:value={variable.name}
				{disabled}
				spellcheck="false"
				autocomplete="off"
			/>
			<input
				class="input flex-1 font-mono text-xs"
				type={variable.secret ? 'password' : 'text'}
				placeholder={placeholder(variable)}
				bind:value={variable.value}
				{disabled}
				spellcheck="false"
				autocomplete="off"
			/>
			<button
				type="button"
				class="btn-ghost px-2 {variable.secret ? 'text-brand-600' : 'text-zinc-400'}"
				title="{t('app.envSecret')}: {t('app.envSecretHint')}"
				aria-label={t('app.envSecret')}
				aria-pressed={!!variable.secret}
				{disabled}
				onclick={() => (variable.secret = !variable.secret)}
			>
				<svg class="size-4" fill="none" viewBox="0 0 24 24" stroke-width="1.8" stroke="currentColor">
					{#if variable.secret}
						<path stroke-linecap="round" stroke-linejoin="round" d="M16.5 10.5V6.75a4.5 4.5 0 1 0-9 0v3.75m-.75 11.25h10.5a2.25 2.25 0 0 0 2.25-2.25v-6.75a2.25 2.25 0 0 0-2.25-2.25H6.75a2.25 2.25 0 0 0-2.25 2.25v6.75a2.25 2.25 0 0 0 2.25 2.25Z" />
					{:else}
						<path stroke-linecap="round" stroke-linejoin="round" d="M13.5 10.5V6.75a4.5 4.5 0 1 1 9 0v3.75M3.75 21.75h10.5a2.25 2.25 0 0 0 2.25-2.25v-6.75a2.25 2.25 0 0 0-2.25-2.25H3.75a2.25 2.25 0 0 0-2.25 2.25v6.75a2.25 2.25 0 0 0 2.25 2.25Z" />
					{/if}
				</svg>
			</button>
			{#if !disabled}
				<button
					type="button"
					class="btn-ghost px-2"
					aria-label={t('common.remove')}
					onclick={() => (env = env.filter((_, j) => j !== i))}
				>
					<svg class="size-4" fill="none" viewBox="0 0 24 24" stroke-width="1.8" stroke="currentColor">
						<path stroke-linecap="round" stroke-linejoin="round" d="M6 18 18 6M6 6l12 12" />
					</svg>
				</button>
			{/if}
		</div>
		{@const problem = referenceProblem(i)}
		{#if problem && !disabled}
			<div class="flex flex-wrap items-center gap-x-3 gap-y-1 rounded-lg border border-amber-200 bg-amber-50 px-3 py-2 text-xs text-amber-800" role="alert">
				<span class="flex-1">
					{problem.kind === 'secret' ? t('app.envSecretRef') : t('app.envUnknownRef', { refs: problem.names })}
				</span>
				{#if problem.kind === 'secret'}
					<button type="button" class="font-medium underline underline-offset-2" onclick={() => (variable.secret = false)}>
						{t('app.envSecretRefFix')}
					</button>
				{/if}
			</div>
		{/if}
	{:else}
		<p class="text-sm text-zinc-500">{t('app.envEmpty')}</p>
	{/each}

	{#if !disabled}
		{#if pasting}
			<div class="rounded-lg border border-zinc-200 bg-zinc-50 p-3">
				<textarea
					class="input h-28 font-mono text-xs"
					placeholder={'DATABASE_URL=postgres://...\nNODE_ENV=production'}
					bind:value={pasted}
				></textarea>
				<p class="hint">{t('app.envPasteHint')}</p>
				<div class="mt-2 flex justify-end gap-2">
					<button type="button" class="btn-ghost" onclick={() => (pasting = false)}>{t('common.cancel')}</button>
					<button type="button" class="btn-secondary" onclick={importDotenv}>{t('app.envImport')}</button>
				</div>
			</div>
		{:else}
			<div class="flex gap-2 pt-1">
				<button type="button" class="btn-secondary" onclick={() => (env = [...env, { name: '', value: '' }])}>
					+ {t('app.envAdd')}
				</button>
				<button type="button" class="btn-ghost" onclick={() => (pasting = true)}>{t('app.envPaste')}</button>
			</div>
		{/if}
	{/if}
</div>
