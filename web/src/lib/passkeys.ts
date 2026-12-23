import { api } from './api';

/** Whether this browser can do it at all. */
export const canUsePasskeys = () => 'PublicKeyCredential' in globalThis;

/** The gateway's challenge, the browser's own dialog, and the answer back to the gateway. */
export async function addPasskey(password: string, name: string): Promise<void> {
  const { id, publicKey } = await api.newPasskey(password);
  const credential = await navigator.credentials.create({ publicKey: PublicKeyCredential.parseCreationOptionsFromJSON(publicKey) });
  if (credential instanceof PublicKeyCredential) await api.addPasskey({ id, name, credential: credential.toJSON() });
}

export async function signInWithPasskey(): Promise<void> {
  const { id, publicKey } = await api.askForPasskey();
  const credential = await navigator.credentials.get({ publicKey: PublicKeyCredential.parseRequestOptionsFromJSON(publicKey) });
  if (credential instanceof PublicKeyCredential) await api.signInWithPasskey({ id, credential: credential.toJSON() });
}

/** The person closed the browser's dialog, which is not a problem worth a message. */
export const wasCancelled = (error: unknown) => error instanceof DOMException && error.name === 'NotAllowedError';
