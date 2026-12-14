<script lang="ts">
	import Modal from '#lib/components/Modal.svelte';
	import { i18n, t } from '#lib/i18n/index.svelte.ts';
	import { fromDateInput, toDateInput } from '#lib/utils/format.ts';
	import { effectiveExpiry } from '#lib/api/types.ts';

	/**
	 * Fecha de término de una organización o un proyecto: aviso + editor.
	 * - `own`: la fecha propia (la que se edita aquí).
	 * - `inherited`: la de la organización, si esto es un proyecto (vence lo que llegue antes).
	 */
	let {
		kind,
		own,
		inherited = null,
		canEdit,
		save
	}: {
		kind: 'org' | 'project';
		own: string | null;
		inherited?: string | null;
		canEdit: boolean;
		save: (expiresAt: string | null) => Promise<void>;
	} = $props();

	const SOON_DAYS = 14;

	const at = $derived(effectiveExpiry(own, inherited));
	const fromOrg = $derived(!!at && at === inherited && at !== own);
	const expired = $derived(!!at && Date.parse(at) <= Date.now());
	const soon = $derived(!!at && !expired && Date.parse(at) - Date.now() < SOON_DAYS * 86_400_000);
	const date = $derived(
		at ? new Date(at).toLocaleDateString(i18n.locale, { day: 'numeric', month: 'long', year: 'numeric' }) : ''
	);

	let editing = $state(false);
	let value = $state('');
	let error = $state<string | null>(null);
	let busy = $state(false);

	/** Abre el editor (también desde fuera, con `bind:this`). */
	export function edit() {
		value = toDateInput(own);
		error = null;
		editing = true;
	}

	async function submit(expiresAt: string | null) {
		busy = true;
		error = null;
		try {
			await save(expiresAt);
			editing = false;
		} catch (err) {
			error = i18n.error(err);
		} finally {
			busy = false;
		}
	}
</script>

{#if at}
	<div
		class="mb-6 flex flex-wrap items-center justify-between gap-3 rounded-lg border px-4 py-3 text-sm
			{expired ? 'border-red-200 bg-red-50 text-red-800' : soon ? 'border-amber-200 bg-amber-50 text-amber-800' : 'border-zinc-200 bg-surface text-zinc-600'}"
		role={expired ? 'alert' : undefined}
	>
		<div>
			<span class="font-medium">
				{expired ? t('expiry.expired', { date }) : t('expiry.until', { date })}
			</span>
			<span class="ml-1">
				{expired ? t(`expiry.expiredHint.${kind}`) : soon ? t('expiry.soonHint') : ''}
				{#if fromOrg}{t('expiry.fromOrg')}{/if}
			</span>
		</div>
		{#if canEdit}
			<button class="btn-secondary px-2.5 py-1 text-xs" onclick={edit}>{t('expiry.change')}</button>
		{/if}
	</div>
{/if}

<Modal bind:open={editing} title={t(`expiry.title.${kind}`)} description={t(`expiry.hint.${kind}`)}>
	<form
		class="space-y-4"
		onsubmit={(e) => {
			e.preventDefault();
			submit(fromDateInput(value));
		}}
	>
		<div>
			<label class="label" for="expiry-date">{t('expiry.date')}</label>
			<input id="expiry-date" class="input" type="date" bind:value required />
			<p class="hint">{t('expiry.dateHint')}</p>
		</div>
		{#if error}<p class="alert-error">{error}</p>{/if}
		<div class="flex flex-wrap justify-between gap-2 pt-2">
			<button type="button" class="btn-ghost" disabled={busy || !own} onclick={() => submit(null)}>
				{t('expiry.remove')}
			</button>
			<div class="flex gap-2">
				<button type="button" class="btn-secondary" onclick={() => (editing = false)}>{t('common.cancel')}</button>
				<button class="btn-primary" disabled={busy || !value}>{busy ? t('common.saving') : t('common.save')}</button>
			</div>
		</div>
	</form>
</Modal>
