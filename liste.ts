import { TelegramClient } from "teleproto";
import { StringSession } from "teleproto/sessions";
import { config } from "dotenv";
config();
// ---------------- CONFIGURATION ----------------
const apiId = process.env.API_ID
const apiHash = process.env.API_HASH
const sessionToken = process.env.SESSION_TOKEN; // Collez ici le token obtenu au premier script
// -----------------------------------------------

(async () => {
  console.log("Connexion...");

  const client = new TelegramClient(new StringSession(sessionToken), apiId, apiHash, {
    connectionRetries: 5,
  });

  // On se connecte simplement (pas besoin de start() interactif car on a le token)
  await client.connect();

  console.log("Récupération de la liste des conversations (dialogs)...\n");

  // Récupère les dernières conversations (limitées par défaut, augmentez limit si besoin)
  const dialogs = await client.getDialogs({ limit: 50 });

  dialogs.forEach((dialog) => {
    // Determine le type approximatif
    let type = "Inconnu";
    if (dialog.isUser) type = "Utilisateur";
    else if (dialog.isGroup) type = "Groupe";
    else if (dialog.isChannel) type = "Canal/SuperGroupe";

    console.log(`------------------------------------------------`);
    console.log(`Nom   : ${dialog.title}`);
    console.log(`ID    : ${dialog.id}`); // C'est cet ID qu'il faudra copier
    console.log(`Type  : ${type}`);
  });

  console.log("\n------------------------------------------------");
  console.log("Copiez l'ID du groupe souhaité (souvent un nombre négatif commençant par -100...)");
  
  await client.disconnect();
})();