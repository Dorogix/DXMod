import { useEffect, useState } from 'react';
import { api } from '../api';
import type { HuntState } from '../api/contract';
import { idleHunt } from '../api/crashCompat';

/** The adapter subscribes first and reads get_hunt once; the core owns persistence. */
export function useHunt(instanceKey: string) {
  const [hunt, setHunt] = useState<HuntState>(idleHunt);
  useEffect(() => {
    setHunt(idleHunt());
    return api.onHunt(setHunt);
  }, [instanceKey]);
  return { hunt, setHunt };
}
