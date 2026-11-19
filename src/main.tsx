import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';

// Placeholder shell. The real interface is built after a design variant
// from design/ is chosen (see docs/SPEC.md, section 10).
function App() {
  return (
    <main style={{ fontFamily: 'system-ui', padding: 16 }}>
      <h1 style={{ fontSize: 18, margin: 0 }}>AFKit</h1>
      <p style={{ fontSize: 13 }}>Каркас приложения. Интерфейс появится после выбора макета.</p>
    </main>
  );
}

createRoot(document.getElementById('root')!).render(
  <StrictMode>
    <App />
  </StrictMode>,
);
