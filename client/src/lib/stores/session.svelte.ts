// Sesión del usuario: quién está conectado y si falta la configuración inicial.

import { goto } from '$app/navigation';
import { api, setUnauthorizedHandler } from '../api/client.ts';
import type { AuthStatus, User } from '../api/types.ts';

class Session {
	user = $state<User | null>(null);
	needsSetup = $state(false);
	/** Proveedor OIDC configurado (nombre para el botón), si hay. */
	oidc = $state<string | null>(null);
	loaded = $state(false);

	async refresh() {
		const status = await api.get<AuthStatus>('/auth/status');
		this.user = status.user;
		this.needsSetup = status.needsSetup;
		this.oidc = status.oidc;
		this.loaded = true;
	}

	async logout() {
		await api.post('/auth/logout');
		this.user = null;
		await goto('/login');
	}
}

export const session = new Session();

// Cualquier 401 de la API manda al login.
setUnauthorizedHandler(() => {
	session.user = null;
	if (location.pathname !== '/login' && !location.pathname.startsWith('/invite/')) goto('/login');
});
