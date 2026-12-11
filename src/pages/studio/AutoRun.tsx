// Starts a request handed to a form once the form holds it: the token
// changes with the request, and each token runs once.

import { useEffect, useRef } from "react";

export function AutoRun({ token, onRun }: { token: number; onRun: () => void }) {
  const seen = useRef(0);
  useEffect(() => {
    if (token === 0 || token === seen.current) {
      return;
    }
    seen.current = token;
    onRun();
  }, [token, onRun]);
  return null;
}
