import React from "react";
import ReactDOM from "react-dom/client";
import App from "./App";
import { ViewerProvider } from "./components/media/Viewer";
import "./index.css";

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>
    <ViewerProvider>
      <App />
    </ViewerProvider>
  </React.StrictMode>,
);
