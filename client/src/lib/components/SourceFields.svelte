<script lang="ts">
	import { t } from '#lib/i18n/index.svelte.ts';
	import type { GitSource } from '#lib/api/types.ts';

	let {
		source = $bindable(),
		disabled = false,
		idPrefix = 'src'
	}: { source: GitSource; disabled?: boolean; idPrefix?: string } = $props();
</script>

<div class="space-y-4">
	<div>
		<label class="label" for="{idPrefix}-repo">{t('src.repo')}</label>
		<input
			id="{idPrefix}-repo"
			class="input font-mono"
			placeholder="https://github.com/usuario/repo"
			bind:value={source.repo}
			{disabled}
			required
			spellcheck="false"
			autocomplete="off"
		/>
		<p class="hint">{t('src.repoHint')}</p>
	</div>
	<div class="grid grid-cols-3 gap-3">
		<div>
			<label class="label" for="{idPrefix}-branch">{t('src.branch')}</label>
			<input id="{idPrefix}-branch" class="input font-mono" bind:value={source.branch} {disabled} required spellcheck="false" />
		</div>
		<div>
			<label class="label" for="{idPrefix}-context">{t('src.context')}</label>
			<input id="{idPrefix}-context" class="input font-mono" bind:value={source.context} {disabled} required spellcheck="false" />
		</div>
		<div>
			<label class="label" for="{idPrefix}-dockerfile">{t('src.dockerfile')}</label>
			<input id="{idPrefix}-dockerfile" class="input font-mono" bind:value={source.dockerfile} {disabled} required spellcheck="false" />
		</div>
	</div>
	<p class="hint -mt-2">{t('src.contextHint')}</p>
	<label class="flex items-center gap-2 text-sm text-zinc-700">
		<input type="checkbox" class="accent-brand-600" bind:checked={source.autoDeploy} {disabled} />
		{t('src.autoDeploy')}
	</label>
</div>
