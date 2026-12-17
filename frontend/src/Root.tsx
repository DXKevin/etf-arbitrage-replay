import { useState } from 'react';
import App from './App';
import RealApp from './RealApp';
import EtfDetails from './EtfDetails';
export default function Root() {
  const [demo, setDemo] = useState(false);
  const params = new URLSearchParams(window.location.search);
  if (params.get('view') === 'etf' && params.get('code')) return <EtfDetails code={params.get('code')!} date={params.get('date') || '2025-11-13'}/>;
  const detail = window.location.pathname.match(/^\/etf\/([^/]+)\/?$/);
  if (detail) return <EtfDetails code={decodeURIComponent(detail[1])} date={new URLSearchParams(window.location.search).get('date') || '2025-11-13'}/>;
  return demo ? <><button className="return-real" onClick={() => setDemo(false)}>返回真实数据</button><App/></> : <RealApp onDemo={() => setDemo(true)}/>;
}
