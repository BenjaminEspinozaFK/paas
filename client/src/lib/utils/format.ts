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
