import { createInterface } from 'node:readline/promises';
import { stdin as input, stdout as output } from 'node:process';
import { config } from 'dotenv';
import { TelegramClient } from 'teleproto';
import { StringSession } from 'teleproto/sessions';

config();

function requiredEnv(name: string): string {
  const value = process.env[name]?.trim();
  if (!value) throw new Error(`La variable ${name} est obligatoire.`);
  return value;
}

async function generateSession(): Promise<void> {
  const apiId = Number(requiredEnv('API_ID'));
  const apiHash = requiredEnv('API_HASH');
  if (!Number.isSafeInteger(apiId) || apiId <= 0) {
    throw new Error('API_ID doit être un entier positif.');
  }

  const readline = createInterface({ input, output });
  const client = new TelegramClient(new StringSession(''), apiId, apiHash, {
    connectionRetries: 5,
  });

  try {
    await client.start({
      phoneNumber: async () => readline.question('Numéro Telegram (+33...) : '),
      phoneCode: async () => readline.question('Code reçu dans Telegram : '),
      password: async () => readline.question('Mot de passe 2FA : '),
      onError: (error) => {
        console.error(`Échec de l’authentification : ${error.message}`);
      },
    });

    console.log('\nConnexion Telegram réussie.');
    console.log('Ajoutez cette valeur à votre fichier .env :');
    console.log(`SESSION_STRING=${client.session.save()}`);
  } finally {
    readline.close();
    await client.disconnect();
  }
}

generateSession().catch((error: unknown) => {
  console.error(error instanceof Error ? error.message : String(error));
  process.exitCode = 1;
});
