import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import "./index.css";
import App from "./App";
import { CompletionBannerView } from "./components/CompletionBannerView";

const isNotificationWindow =
  typeof window !== "undefined" &&
  new URLSearchParams(window.location.search).get("mode") === "notification";

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    {isNotificationWindow ? <CompletionBannerView /> : <App />}
  </StrictMode>
);
