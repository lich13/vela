import "./styles/tokens.css";
import "./styles/base.css";
import "./styles/shell.css";
import "./styles/dialogs.css";
import { followAccent } from "./accent";
import App from "./App";
import { native } from "./bridge";
import { guardContextMenu } from "./context-menu";

// macOS draws the sidebar's material behind the page: see `main_window.rs`.
if (native && navigator.userAgent.includes("Macintosh"))
  document.documentElement.dataset.material = "";
followAccent();
guardContextMenu();

export default App;
