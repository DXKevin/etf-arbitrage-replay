import React from 'react';
import { createRoot } from 'react-dom/client';
import Root from './Root';
import './console.css';
import './dense.css';
import './real.css';
import './details.css';
import './workspace.css';
createRoot(document.getElementById('root')!).render(<React.StrictMode><Root /></React.StrictMode>);
