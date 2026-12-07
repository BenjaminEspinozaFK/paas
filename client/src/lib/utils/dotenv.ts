/** Convierte el texto de un .env en variables. Ignora comentarios y líneas vacías. */
export function parseDotenv(text: string) {
	return text
		.split('\n')
		.map((l) => l.trim())
		.filter((l) => l && !l.startsWith('#') && l.includes('='))
		.map((l) => {
			const line = l.replace(/^export\s+/, '');
			const idx = line.indexOf('=');
			let value = line.slice(idx + 1).trim();
			if (/^(['"]).*\1$/.test(value)) value = value.slice(1, -1);
			return { name: line.slice(0, idx).trim(), value };
		});
}
