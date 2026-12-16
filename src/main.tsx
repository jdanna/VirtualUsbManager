import React from 'react'
import { createRoot } from 'react-dom/client'
import { App } from './App'
import './styles.css'

// `npm run dev:mock` serves the UI with a fake backend (src/dev/mock.ts).
if (import.meta.env.VITE_MOCK) await import('./dev/mock')

createRoot(document.getElementById('root') as HTMLElement).render(
  <React.StrictMode>
    <App />
  </React.StrictMode>
)
