// alice signed in at /move to harbor, at its PDS, to move it here: the
// move's page then shows what moving it would make of it, until it starts.
export default async ({ world, who, page }) => {
  const p = await page('alice');
  await p.goto(`${world.base}/move`, { waitUntil: 'networkidle' });
  const handle = p.getByRole('combobox', { name: 'The account to move' });
  await handle.fill(who.harbor.handle);
  await handle.press('Enter');
  await p.waitForURL((u) => u.origin === new URL(world.pds).origin);
  const password = p.getByRole('textbox', { name: 'Password' });
  await password.fill(who.harbor.password);
  await p.getByRole('button', { name: 'Sign in' }).click();
  await p.getByRole('button', { name: /^(accept|authorize|allow)$/i }).click();
  await p.getByRole('button', { name: 'Copy the account' }).waitFor({ timeout: 30_000 });
  await p.context().close();
};
