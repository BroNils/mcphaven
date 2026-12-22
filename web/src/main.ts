import '@fontsource-variable/schibsted-grotesk/wght.css';
import { mount } from 'svelte';
import App from './App.svelte';
import './app.css';
import { language } from './lib/text';

document.documentElement.lang = language;
mount(App, { target: document.getElementById('app')! });
