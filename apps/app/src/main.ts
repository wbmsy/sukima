import { mount } from "svelte";
import App from "./App.svelte";
import "./app.css";
import { applySavedTheme } from "./lib/theme";

applySavedTheme();

const target = document.getElementById("app");
if (!target) throw new Error("#app not found");
export default mount(App, { target });
