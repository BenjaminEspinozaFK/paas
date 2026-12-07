<script lang="ts">
	let { size = 'md' }: { size?: 'md' | 'lg' } = $props();
</script>

<span class="inline-flex items-center gap-2 font-semibold tracking-tight text-zinc-900 {size === 'lg' ? 'text-2xl' : 'text-base'}">
	<span
		class="flex items-center justify-center rounded-lg bg-gradient-to-br from-brand-500 to-brand-700 text-white shadow-sm
			{size === 'lg' ? 'size-10' : 'size-7'}"
	>
		<!-- Tres capas apiladas: apps sobre la plataforma. -->
		<svg class={size === 'lg' ? 'size-6' : 'size-4'} viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2">
			<path stroke-linecap="round" stroke-linejoin="round" d="m12 3 8.5 4.5L12 12 3.5 7.5 12 3Z" />
			<path stroke-linecap="round" stroke-linejoin="round" d="m3.5 12 8.5 4.5 8.5-4.5" opacity=".75" />
			<path stroke-linecap="round" stroke-linejoin="round" d="m3.5 16.5 8.5 4.5 8.5-4.5" opacity=".5" />
		</svg>
	</span>
	paas
</span>
