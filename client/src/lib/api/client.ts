// Cliente HTTP de la API. La sesión viaja en una cookie HttpOnly,
// así que el frontend nunca maneja tokens.

export class ApiError extends Error {
	status: number;
	code: string;
	field?: string;

	constructor(status: number, code: string, message: string, field?: string) {
		super(message);
		this.status = status;
		this.code = code;
		this.field = field;
	}
}

type Handler401 = () => void;
let onUnauthorized: Handler401 = () => {};

/** Lo registra la sesión: qué hacer si el servidor responde 401. */
export function setUnauthorizedHandler(handler: Handler401) {
	onUnauthorized = handler;
}

const BASE = '/api/v1';

async function request<T>(method: string, path: string, body?: unknown): Promise<T> {
	const res = await fetch(BASE + path, {
		method,
		headers: body === undefined ? {} : { 'content-type': 'application/json' },
		body: body === undefined ? undefined : JSON.stringify(body),
		credentials: 'same-origin'
	});

	if (!res.ok) {
		let data: { error?: string; message?: string; field?: string } = {};
		try {
			data = await res.json();
		} catch {
			// respuesta sin JSON (por ejemplo, la API está caída)
		}
		const err = new ApiError(
			res.status,
			data.error ?? (res.status >= 500 ? 'internal' : 'unknown'),
			data.message ?? res.statusText,
			data.field
		);
		if (err.code === 'unauthorized') onUnauthorized();
		throw err;
	}
	if (res.status === 204) return undefined as T;
	const text = await res.text();
	return (text ? JSON.parse(text) : undefined) as T;
}

export const api = {
	get: <T>(path: string) => request<T>('GET', path),
	post: <T>(path: string, body?: unknown) => request<T>('POST', path, body ?? {}),
	put: <T>(path: string, body: unknown) => request<T>('PUT', path, body),
	patch: <T>(path: string, body: unknown) => request<T>('PATCH', path, body),
	del: <T = void>(path: string) => request<T>('DELETE', path)
};

/** URL de un stream SSE de la API. */
export const streamUrl = (path: string) => BASE + path;

/** Rutas de la API para un proyecto. */
export const projectPath = (org: string, project: string) => `/orgs/${org}/projects/${project}`;
