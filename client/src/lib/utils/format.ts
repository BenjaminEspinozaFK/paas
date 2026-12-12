/** "Mi Empresa S.A." → "mi-empresa-s-a" (válido como identificador de Kubernetes). */
export function slugify(value: string, max = 30) {
	return value
		.normalize('NFD')
		.replace(/[\u0300-\u036f]/g, '')
		.toLowerCase()
		.replace(/[^a-z0-9]+/g, '-')
		.replace(/^[^a-z]+/, '')
		.slice(0, max)
		.replace(/-+$/, '');
}

const gradients = [
	'from-brand-500 to-brand-700',
	'from-sky-500 to-cyan-600',
	'from-emerald-500 to-teal-600',
	'from-amber-500 to-orange-600',
	'from-pink-500 to-rose-600'
];

/** Color estable para un avatar a partir de un texto. */
export function gradientFor(text: string) {
	const sum = [...text].reduce((acc, c) => acc + c.charCodeAt(0), 0);
	return gradients[sum % gradients.length];
}

const SUFFIXES: Record<string, number> = {
	m: 1e-3,
	k: 1e3,
	M: 1e6,
	G: 1e9,
	T: 1e12,
	Ki: 2 ** 10,
	Mi: 2 ** 20,
	Gi: 2 ** 30,
	Ti: 2 ** 40
};

/** Cantidad de Kubernetes a número: "500m" → 0.5, "1Gi" → 1073741824. */
export function parseQuantity(value: string): number {
	const match = /^([0-9.]+)([a-zA-Z]*)$/.exec(value.trim());
	if (!match) return 0;
	return Number(match[1]) * (SUFFIXES[match[2]] ?? 1);
}

/** Cantidad legible: CPU en núcleos ("0.5"), bytes en Mi/Gi ("512 Mi", "1.5 Gi"). */
export function formatQuantity(value: string, kind: 'cpu' | 'bytes' | 'count'): string {
	const n = parseQuantity(value);
	const round = (x: number) => String(Math.round(x * 100) / 100);
	if (kind === 'cpu') return round(n);
	if (kind === 'bytes' && n === 0) return '0';
	if (kind === 'bytes') return n >= 2 ** 30 ? `${round(n / 2 ** 30)} Gi` : `${round(n / 2 ** 20)} Mi`;
	return round(n);
}

/** "2026-12-31T23:59:59Z" → valor de un <input type="date"> en la zona local. */
export function toDateInput(iso: string | null): string {
	if (!iso) return '';
	const d = new Date(iso);
	const pad = (n: number) => String(n).padStart(2, '0');
	return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
}

/** Fecha de un <input type="date"> → fin de ese día en la zona local, en ISO. */
export function fromDateInput(value: string): string | null {
	if (!value) return null;
	const [y, m, d] = value.split('-').map(Number);
	return new Date(y, m - 1, d, 23, 59, 59).toISOString();
}
