// Datos en vivo vía Server-Sent Events.

import { streamUrl } from '../api/client.ts';
import type { AppView, DatabaseView } from '../api/types.ts';

/**
 * Estado en vivo de las apps de un proyecto.
 * El servidor envía `reset` → `app`… → `ready`, y luego `app` / `deleted` con cada cambio.
 */
export class ProjectLive {
	apps = $state<AppView[]>([]);
	databases = $state<DatabaseView[]>([]);
	databasesLoaded = $state(false);
	connected = $state(false);
	loaded = $state(false);
	#source: EventSource | null = null;
	#pending: Map<string, AppView> | null = null;
	#pendingDbs: Map<string, DatabaseView> | null = null;
	#path: string;

	constructor(path: string) {
		this.#path = path;
	}

	start() {
		this.stop();
		const source = new EventSource(streamUrl(`${this.#path}/events`));
		this.#source = source;

		source.onopen = () => (this.connected = true);
		source.onerror = () => (this.connected = false);
		// Durante la carga inicial acumulamos y publicamos todo junto (sin parpadeos).
		source.addEventListener('reset', () => (this.#pending = new Map()));
		source.addEventListener('ready', () => {
			if (this.#pending) this.apps = sorted([...this.#pending.values()]);
			this.#pending = null;
			this.loaded = true;
		});
		source.addEventListener('app', (e) => {
			const app: AppView = JSON.parse(e.data);
			if (this.#pending) {
				this.#pending.set(app.name, app);
			} else {
				this.apps = sorted([...this.apps.filter((a) => a.name !== app.name), app]);
			}
		});
		source.addEventListener('deleted', (e) => {
			this.apps = this.apps.filter((a) => a.name !== e.data);
		});

		// Bases de datos: mismo protocolo con sus propios eventos.
		source.addEventListener('databases-reset', () => (this.#pendingDbs = new Map()));
		source.addEventListener('databases-ready', () => {
			if (this.#pendingDbs) this.databases = sorted([...this.#pendingDbs.values()]);
			this.#pendingDbs = null;
			this.databasesLoaded = true;
		});
		source.addEventListener('database', (e) => {
			const db: DatabaseView = JSON.parse(e.data);
			if (this.#pendingDbs) this.#pendingDbs.set(db.name, db);
			else this.databases = sorted([...this.databases.filter((d) => d.name !== db.name), db]);
		});
		source.addEventListener('database-deleted', (e) => {
			this.databases = this.databases.filter((d) => d.name !== e.data);
		});
	}

	stop() {
		this.#source?.close();
		this.#source = null;
		this.connected = false;
	}

	/** Actualización optimista tras una respuesta de la API. */
	upsert(app: AppView) {
		this.apps = sorted([...this.apps.filter((a) => a.name !== app.name), app]);
	}
}

const sorted = <T extends { name: string }>(items: T[]) =>
	items.sort((a, b) => a.name.localeCompare(b.name));

export interface LogLine {
	id: number;
	pod: string;
	line: string;
	/** Aviso de la plataforma (réplica iniciada/detenida/caída), no una línea de la app. */
	system?: 'started' | 'ended' | 'previous';
}

const MAX_LINES = 2000;

/** Logs en vivo de todas las réplicas de una app. */
export class LogStream {
	lines = $state<LogLine[]>([]);
	info = $state<string | null>(null);
	#source: EventSource | null = null;
	#nextId = 0;
	#path: string;

	constructor(path: string) {
		this.#path = path;
	}

	start() {
		this.stop();
		const source = new EventSource(streamUrl(`${this.#path}/logs`));
		this.#source = source;
		// Cada (re)conexión reenvía las últimas líneas: empezamos de cero.
		source.addEventListener('reset', () => {
			this.lines = [];
			this.info = null;
		});
		source.addEventListener('info', (e) => (this.info = e.data));
		source.addEventListener('log', (e) => {
			const { pod, line } = JSON.parse(e.data);
			this.#push({ id: this.#nextId++, pod, line });
		});
		// Réplicas que aparecen o terminan (al escalar, redesplegar o reiniciar).
		source.addEventListener('pod', (e) => {
			const { pod, state } = JSON.parse(e.data);
			this.#push({ id: this.#nextId++, pod, line: '', system: state });
		});
	}

	#push(line: LogLine) {
		this.info = null;
		const next = [...this.lines, line];
		this.lines = next.length > MAX_LINES ? next.slice(-MAX_LINES) : next;
	}

	clear() {
		this.lines = [];
	}

	stop() {
		this.#source?.close();
		this.#source = null;
	}
}
