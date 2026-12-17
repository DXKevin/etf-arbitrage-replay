import { useState } from 'react';
import App from './App';
import RealApp from './RealApp';
export default function Root() {
  const [demo, setDemo] = useState(false);
  return demo ? <><button className="return-real" onClick={() => setDemo(false)}>返回真实数据</button><App/></> : <RealApp onDemo={() => setDemo(true)}/>;
}
