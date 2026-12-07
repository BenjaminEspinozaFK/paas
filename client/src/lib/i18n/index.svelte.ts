// i18n mínima: diccionarios planos + interpolación `{nombre}`.
// Agregar un idioma = un archivo nuevo junto a `es.ts`/`en.ts` y registrarlo aquí.

import { ApiError } from '../api/client.ts';
import { en } from './en.ts';
import { es, type MessageKey } from './es.ts';

const dictionaries = { es, en };
export type Locale = keyof typeof dictionaries;
export const LOCALES: Locale[] = ['es', 'en'];

function initialLocale(): Locale {
	const saved = typeof localStorage !== 'undefined' ? localStorage.getItem('locale') : null;
	if (saved === 'es' || saved === 'en') return saved;
	return typeof navigator !== 'undefined' && navigator.language.startsWith('en') ? 'en' : 'es';
}

class I18n {
	locale = $state<Locale>(initialLocale());

	set(locale: Locale) {
		this.locale = locale;
		localStorage.setItem('locale', locale);
		document.documentElement.lang = locale;
	}

	t = (key: MessageKey, params: Record<string, string | number> = {}): string => {
		const template = dictionaries[this.locale][key] ?? key;
		return template.replace(/\{(\w+)\}/g, (_, name) => String(params[name] ?? `{${name}}`));
	};

	/** Mensaje legible para un error de la API (o de red). */
	error = (err: unknown): string => {
		if (!(err instanceof ApiError)) return this.t('errors.unknown', { message: String(err) });
		if (err.code === 'validation' && err.field) {
			const fieldKey = `fields.${err.field}` as MessageKey;
			const field = fieldKey in es ? this.t(fieldKey) : err.field;
			return this.t('errors.validation', { field, message: err.message });
		}
		const key = `errors.${err.code}` as MessageKey;
		return key in es ? this.t(key, { message: err.message }) : this.t('errors.unknown', { message: err.message });
	};

	/** "hace 3 minutos", "in 2 days"… */
	ago = (iso: string | null | undefined): string => {
		if (!iso) return '';
		const seconds = Math.round((new Date(iso).getTime() - Date.now()) / 1000);
		if (Math.abs(seconds) < 45) return this.t('time.justNow');
		const rtf = new Intl.RelativeTimeFormat(this.locale, { numeric: 'auto' });
		const units: [Intl.RelativeTimeFormatUnit, number][] = [
			['day', 86400],
			['hour', 3600],
			['minute', 60]
		];
		for (const [unit, size] of units) {
			if (Math.abs(seconds) >= size) return rtf.format(Math.round(seconds / size), unit);
		}
		return rtf.format(seconds, 'second');
	};
}

export const i18n = new I18n();
export const t = i18n.t;
