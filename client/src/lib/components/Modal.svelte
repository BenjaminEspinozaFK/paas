<script lang="ts">
	import type { Snippet } from 'svelte';

	let {
		open = $bindable(false),
		title,
		description,
		wide = false,
		children
	}: { open: boolean; title: string; description?: string; wide?: boolean; children: Snippet } = $props();

	let dialog: HTMLDialogElement;

	// <dialog> nativo: accesible, con foco atrapado y cierre con Esc.
	$effect(() => {
		if (open && !dialog.open) dialog.showModal();
		if (!open && dialog.open) dialog.close();
	});
</script>

<dialog
	bind:this={dialog}
	onclose={() => (open = false)}
	onclick={(e) => e.target === dialog && (open = false)}
	class="m-auto w-full {wide ? 'max-w-3xl' : 'max-w-lg'} rounded-2xl bg-white p-0 shadow-2xl backdrop:bg-zinc-950/40 backdrop:backdrop-blur-[2px]"
>
	{#if open}
		<div class="p-6">
			<h2 class="text-lg font-semibold text-zinc-900">{title}</h2>
			{#if description}
				<p class="mt-1 text-sm text-zinc-500">{description}</p>
			{/if}
			<div class="mt-5">
				{@render children()}
			</div>
		</div>
	{/if}
</dialog>
