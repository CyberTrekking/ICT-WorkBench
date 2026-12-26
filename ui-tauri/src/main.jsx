import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';
import App from './App.jsx';
import { AppearanceProvider } from './appearance/AppearanceProvider.jsx';
import './app.css';

createRoot(document.getElementById('app')).render(
  <StrictMode>
    <AppearanceProvider>
      <App />
    </AppearanceProvider>
  </StrictMode>,
);
