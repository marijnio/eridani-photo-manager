import { buildApp } from './app.js';

const PORT = Number(process.env.PORT || 3847);
const HOST = process.env.HOST || '127.0.0.1';

async function main() {
  const app = await buildApp();
  await app.listen({ port: PORT, host: HOST });
  console.log(`Eridani Photo Manager API listening at http://${HOST}:${PORT}`);
}

main().catch((err) => {
  console.error('Failed to start Eridani server:', err);
  process.exit(1);
});
