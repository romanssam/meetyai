import "@ui-sdk/core/web.css";
import "@fontsource-variable/onest";
import { createRoot } from "react-dom/client";
import { Workspace } from "./presentation/Workspace";
import "./style.css";
import "./workspace.css";

createRoot(document.getElementById("root")!).render(<Workspace />);
