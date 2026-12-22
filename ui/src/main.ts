import { mount } from 'svelte';
import './app.css';
import App from './App.svelte';

// `npm run dev` in an ordinary browser: core commands are replaced by a stub. Not part of the build.
if (import.meta.env.DEV && !('__TAURI_INTERNALS__' in window)) {
    await import('./dev-mock');
}

export default mount(App, { target: document.getElementById('app')! });
