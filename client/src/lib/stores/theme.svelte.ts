// Tema claro / oscuro / el del sistema. La elección se guarda en el navegador
// y se aplica como `data-theme` en <html> (ver la paleta oscura en layout.css).
// app.html lo aplica antes de pintar, para que no parpadee al cargar.

export type ThemeChoice = 'light' | 'dark' | 'system';
export const THEMES: ThemeChoice[] = ['light', 'dark', 'system'];

const media = typeof matchMedia !== 'undefined' ? matchMedia('(prefers-color-scheme: dark)') : null;

function saved(): ThemeChoice {
	const value = typeof localStorage !== 'undefined' ? localStorage.getItem('theme') : null;
	return value === 'light' || value === 'dark' ? value : 'system';
}

class Theme {
	choice = $state<ThemeChoice>(saved());

	set(choice: ThemeChoice) {
		this.choice = choice;
		if (choice === 'system') localStorage.removeItem('theme');
		else localStorage.setItem('theme', choice);
		this.apply();
	}

	apply() {
		const dark = this.choice === 'dark' || (this.choice === 'system' && !!media?.matches);
		document.documentElement.dataset.theme = dark ? 'dark' : 'light';
	}
}

export const theme = new Theme();

// Con "sistema", seguir los cambios del sistema operativo en vivo.
media?.addEventListener('change', () => {
	if (theme.choice === 'system') theme.apply();
});
