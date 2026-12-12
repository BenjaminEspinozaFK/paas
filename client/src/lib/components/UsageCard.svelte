<script lang="ts">
	import { api } from '#lib/api/client.ts';
	import Modal from '#lib/components/Modal.svelte';
	import { i18n, t } from '#lib/i18n/index.svelte.ts';
	import { formatQuantity, parseQuantity } from '#lib/utils/format.ts';
	import type { ProjectUsage, QuotaOverride } from '#lib/api/types.ts';

	/** `canSetQuota`: solo los administradores de la plataforma ajustan cuotas. */
	let { base, canSetQuota }: { base: string; canSetQuota: boolean } = $props();

	let usage = $state<ProjectUsage | null>(null);

	async function load() {
		try {
			usage = await api.get<ProjectUsage>(`${base}/usage`);
		} catch {
			// Sin datos de uso la página sigue funcionando; se reintenta en la próxima vuelta.
		}
	}

	// El uso cambia al escalar o desplegar: lo refrescamos cada pocos segundos.
	$effect(() => {
		load();
		const timer = setInterval(load, 15_000);
		return () => clearInterval(timer);
	});

	type Kind = 'cpu' | 'bytes' | 'count';
	const rows = $derived(
		usage
			? ([
					['quota.cpu', usage.cpu, 'cpu'],
					['quota.memory', usage.memory, 'bytes'],
					['quota.storage', usage.storage, 'bytes'],
					['quota.pods', usage.pods, 'count']
				] as const)
			: []
	);

	function percent(used: string, hard: string) {
		const h = parseQuantity(hard);
		return h > 0 ? Math.min(100, Math.round((parseQuantity(used) / h) * 100)) : 0;
	}

	function barColor(p: number) {
		return p >= 90 ? 'bg-red-500' : p >= 70 ? 'bg-amber-500' : 'bg-brand-500';
	}

	// ---- Ajustar cuota ----
	let editing = $state(false);
	let cpu = $state('');
	let memory = $state('');
	let storage = $state('');
	let pods = $state('');
	let error = $state<string | null>(null);
	let busy = $state(false);

	function openEdit() {
		if (!usage) return;
		cpu = formatQuantity(usage.cpu.hard, 'cpu');
		memory = String(parseQuantity(usage.memory.hard) / 2 ** 30);
		storage = String(parseQuantity(usage.storage.hard) / 2 ** 30);
		pods = usage.pods.hard;
		error = null;
		editing = true;
	}

	async function save(input: QuotaOverride) {
		busy = true;
		error = null;
		try {
			usage = await api.put<ProjectUsage>(`${base}/quota`, input);
			editing = false;
		} catch (err) {
			error = i18n.error(err);
		} finally {
			busy = false;
		}
	}

	function submit(e: SubmitEvent) {
		e.preventDefault();
		const value = (v: string, unit = '') => (v.trim() ? `${v.trim()}${unit}` : null);
		save({
			cpu: value(cpu),
			memory: value(memory, 'Gi'),
			storage: value(storage, 'Gi'),
			pods: pods.trim() ? Number(pods) : null
		});
	}
</script>

{#if usage}
	<section class="card mb-8 px-5 py-4" aria-label={t('quota.title')}>
		<div class="mb-3 flex items-center justify-between gap-3">
			<h2 class="text-sm font-semibold">
				{t('quota.title')}
				<span class="ml-1 font-normal text-zinc-500">· {usage.custom ? t('quota.custom') : t('quota.default')}</span>
			</h2>
			{#if canSetQuota}
				<button class="btn-ghost -my-1 px-2 py-1 text-xs" onclick={openEdit}>{t('quota.edit')}</button>
			{/if}
		</div>
		<div class="grid gap-x-8 gap-y-3 sm:grid-cols-2 lg:grid-cols-4">
			{#each rows as [label, item, kind] (label)}
				{@const p = percent(item.used, item.hard)}
				<div>
					<div class="flex items-baseline justify-between text-xs">
						<span class="font-medium text-zinc-600">{t(label)}</span>
						<span class="text-zinc-500 tabular-nums">
							{formatQuantity(item.used, kind as Kind)} / {formatQuantity(item.hard, kind as Kind)}
						</span>
					</div>
					<div class="mt-1.5 h-1.5 overflow-hidden rounded-full bg-zinc-100" role="meter" aria-valuenow={p} aria-valuemin={0} aria-valuemax={100} aria-label={t(label)}>
						<div class="h-full rounded-full transition-all {barColor(p)}" style="width: {p}%"></div>
					</div>
				</div>
			{/each}
		</div>
		<p class="hint mt-3">{t('quota.hint')}</p>
	</section>
{/if}

<Modal bind:open={editing} title={t('quota.editTitle')} description={t('quota.editHint')}>
	<form class="space-y-4" onsubmit={submit}>
		<div class="grid grid-cols-2 gap-3">
			<div>
				<label class="label" for="q-cpu">{t('quota.cpuCores')}</label>
				<input id="q-cpu" class="input" type="number" min="0.1" step="0.1" bind:value={cpu} />
			</div>
			<div>
				<label class="label" for="q-mem">{t('quota.memoryGi')}</label>
				<input id="q-mem" class="input" type="number" min="0.25" step="0.25" bind:value={memory} />
			</div>
			<div>
				<label class="label" for="q-sto">{t('quota.storageGi')}</label>
				<input id="q-sto" class="input" type="number" min="1" step="1" bind:value={storage} />
			</div>
			<div>
				<label class="label" for="q-pods">{t('quota.pods')}</label>
				<input id="q-pods" class="input" type="number" min="1" max="500" step="1" bind:value={pods} />
			</div>
		</div>
		{#if error}<p class="alert-error">{error}</p>{/if}
		<div class="flex flex-wrap justify-between gap-2 pt-2">
			<button
				type="button"
				class="btn-ghost"
				disabled={busy || !usage?.custom}
				onclick={() => save({ cpu: null, memory: null, storage: null, pods: null })}
			>
				{t('quota.reset')}
			</button>
			<div class="flex gap-2">
				<button type="button" class="btn-secondary" onclick={() => (editing = false)}>{t('common.cancel')}</button>
				<button class="btn-primary" disabled={busy}>{busy ? t('common.saving') : t('common.save')}</button>
			</div>
		</div>
	</form>
</Modal>
