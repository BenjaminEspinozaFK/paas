// Tipos de la API (espejo de server/api/src/domain/models.rs).

export type Role = 'viewer' | 'developer' | 'admin' | 'owner';
export type Phase = 'Pending' | 'Deploying' | 'Running' | 'Stopped' | 'Failed';

/** Problemas que el operator reconoce (ver server/operator/src/diagnose.rs). */
export type AppIssue =
	| 'ImagePullFailed'
	| 'CrashLooping'
	| 'OutOfMemory'
	| 'PortNotListening'
	| 'ConfigError'
	| 'Unschedulable'
	| 'DeployTimeout';

export interface User {
	id: string;
	email: string;
	name: string;
	isAdmin: boolean;
}

export interface AuthStatus {
	needsSetup: boolean;
	user: User | null;
}

export interface OrgSummary {
	slug: string;
	name: string;
	role: Role;
	projectCount: number;
}

export interface Org {
	slug: string;
	name: string;
	role: Role;
}

export interface Member {
	userId: string;
	email: string;
	name: string;
	role: Role;
}

export interface Project {
	slug: string;
	name: string;
	namespace: string;
	createdAt: string;
}

export interface EnvVar {
	name: string;
	value: string;
	/** El valor vive en un Secret de Kubernetes y nunca vuelve al navegador. */
	secret?: boolean;
}

/** Ruta del dominio de una app que atiende otra app del proyecto. */
export interface Route {
	path: string;
	app: string;
	/** Quita el prefijo antes de reenviar (`/api/tasks` → `/tasks`). */
	stripPrefix?: boolean;
}

export type DatabasePhase = 'Pending' | 'Provisioning' | 'Ready' | 'Failed';

export interface DatabaseView {
	name: string;
	engine: 'Postgres';
	version: string;
	storage: string;
	phase: DatabasePhase;
	issue: AppIssue | null;
	message: string | null;
	host: string;
	port: number;
	createdAt: string | null;
}

export interface DatabaseCredentials {
	host: string;
	port: string;
	user: string;
	password: string;
	database: string;
	url: string;
}

/** Valor con el que la API muestra los valores ocultos. */
export const MASKED_VALUE = '••••••••';
export const POSTGRES_VERSIONS = ['17', '16', '18'];

export interface AppView {
	name: string;
	image: string;
	port: number;
	replicas: number;
	readyReplicas: number;
	env: EnvVar[];
	host: string | null;
	database: string | null;
	routes: Route[];
	phase: Phase;
	url: string | null;
	issue: AppIssue | null;
	message: string | null;
	restarts: number;
	createdAt: string | null;
}

export interface UserRow extends User {
	createdAt: string;
}

export const ROLES: Role[] = ['viewer', 'developer', 'admin', 'owner'];

/** ¿`role` tiene al menos los permisos de `min`? */
export function can(role: Role | undefined, min: Role): boolean {
	return role !== undefined && ROLES.indexOf(role) >= ROLES.indexOf(min);
}
