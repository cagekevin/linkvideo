import { ToastProvider } from "./components/ui/Toast";
import { AppShell } from "./features/shell/AppShell";

export default function App() {
  return (
    <ToastProvider>
      <AppShell />
    </ToastProvider>
  );
}
