import { createRoot } from "react-dom/client";
import { useCaptureSession } from "./application/useCaptureSession";
import { tauriCapture } from "./infrastructure/tauriCapture";
import { Studio } from "./presentation/Studio";
import "./style.css";

function App() {
  const capture = useCaptureSession(tauriCapture);
  return <Studio capture={capture} />;
}

createRoot(document.getElementById("root")!).render(<App />);
