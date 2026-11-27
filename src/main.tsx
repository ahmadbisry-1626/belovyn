import "@fontsource-variable/fredoka";
import React from "react";
import ReactDOM from "react-dom/client";
import App from "./App";
import EyedropperLoupe from "./components/tools/EyedropperLoupe";
import "./index.css";

const isLoupe =
  new URLSearchParams(window.location.search).get("window") === "loupe";

ReactDOM.createRoot(document.getElementById("root")!).render(
  <React.StrictMode>{isLoupe ? <EyedropperLoupe /> : <App />}</React.StrictMode>
);
