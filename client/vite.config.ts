import tailwindcss from '@tailwindcss/vite';
import adapter from '@sveltejs/adapter-static';
import { sveltekit } from '@sveltejs/kit/vite';
import { defineConfig } from 'vite';

export default defineConfig({
	plugins: [
		tailwindcss(),
		sveltekit({
			compilerOptions: {
				// Force runes mode for the project, except for libraries. Can be removed in svelte 6.
				runes: ({ filename }) =>
					filename.split(/[/\\]/).includes('node_modules') ? undefined : true
			},
			// SPA: el backend en Rust sirve index.html para cualquier ruta.
			adapter: adapter({ fallback: 'index.html' })
		})
	],
	server: {
		port: 5173,
		// En desarrollo, Vite reenvía /api al backend (`make api`).
		proxy: { '/api': 'http://127.0.0.1:8090' }
	}
});
