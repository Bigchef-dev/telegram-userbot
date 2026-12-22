import { TelegramClient } from "teleproto";
import { StringSession } from "teleproto/sessions";
import * as fs from "fs";
import { config } from "dotenv";
config();
// ---------------- CONFIGURATION ----------------
const apiId = Number(process.env.API_ID); // VOS CREDENTIALS
const apiHash = process.env.API_HASH || "";
const sessionToken = process.env.SESSION_TOKEN;

const INPUT_CSV = "global_participants_unique.csv";

// IMPORTANT : Le nom de la colonne qui contient l'ID unique de l'utilisateur dans votre CSV.
// Dans le script précédent, l'entête était "ID".
const ID_COLUMN_NAME = "ID"; 

// --- VOTRE MESSAGE DYNAMIQUE ---
// Utilisez exactement les noms de vos entêtes CSV entre accolades.
// Si votre CSV a les colonnes : "ID,Username,Prénom,Ville"
// Vous pouvez écrire :
const MESSAGE_TEMPLATE = `Bonjour {Prénom}, je me permets de t'envoyer un petit message puisqu'il reste jusqu'au 4 février pour s'inscrire sur les listes électorales !
Avec les municipales qui arrivent, c'est important que tous nos sympathisant•es s'inscrivent à Rennes, alors je te mets le lien juste ici : https://www.inscriptionelectorale.service-public.fr/

Si t'es déjà sur les listes ou si t'es pas à Rennes hésite pas à me le dire, et si tu t'inscris pense à me le dire aussi 🫶 (comme ça t'auras plus à recevoir d'autres messages de ma part mdr)`;

// Délais (Anti-Ban)
const MIN_DELAY_SEC = 30;
const MAX_DELAY_SEC = 60;
// -----------------------------------------------

// Fonction simple pour parser une ligne CSV en gérant les guillemets
const splitCsvLine = (line: string): string[] => {
    // Regex qui sépare par virgule SAUF si c'est entre guillemets
    const matches = line.match(/(".*?"|[^",\s]+)(?=\s*,|\s*$)/g);
    if (!matches) return [];
    return matches.map(m => m.replace(/^"|"$/g, '').trim());
};

const randomSleep = async () => {
    const delay = Math.floor(Math.random() * (MAX_DELAY_SEC - MIN_DELAY_SEC + 1) + MIN_DELAY_SEC);
    console.log(`⏳ Attente de ${delay} secondes...`);
    return new Promise(resolve => setTimeout(resolve, delay * 1000));
};

(async () => {
  console.log("Connexion...");
  const client = new TelegramClient(new StringSession(sessionToken), apiId, apiHash, {
    connectionRetries: 5,
  });
  await client.connect();
  console.log("✅ Connecté !");

  // Lecture du fichier
  const fileContent = fs.readFileSync(INPUT_CSV, "utf-8");
  const lines = fileContent.split("\n").filter(l => l.trim() !== "");

  if (lines.length < 2) {
      console.error("Le fichier CSV semble vide ou n'a pas d'entêtes.");
      process.exit(1);
  }

  // 1. Récupération des entêtes
  const headers = splitCsvLine(lines[0]);
  console.log("Entêtes détectés :", headers);

  // Vérification que la colonne ID existe
  const idIndex = headers.indexOf(ID_COLUMN_NAME);
  if (idIndex === -1) {
      console.error(`❌ Erreur : La colonne ID nommée "${ID_COLUMN_NAME}" est introuvable dans les entêtes CSV.`);
      console.error(`Entêtes trouvés : ${headers.join(", ")}`);
      process.exit(1);
  }

  const dataLines = lines.slice(1);
  console.log(`Chargement de ${dataLines.length} destinataires.\n`);

  let successCount = 0;

  for (let i = 0; i < dataLines.length; i++) {
      const rawValues = splitCsvLine(dataLines[i]);
      
      // Sécurité : ignorer les lignes malformées
      if (rawValues.length !== headers.length) {
          console.warn(`⚠️ Ligne ${i+2} ignorée (nombre de colonnes incorrect)`);
          continue;
      }

      // 2. Création de l'objet dynamique { "Entete": "Valeur" }
      const userData: Record<string, string> = {};
      headers.forEach((header, index) => {
          userData[header] = rawValues[index];
      });

      const userId = userData[ID_COLUMN_NAME];
      if (!userId) continue;

      // 3. Remplacement dynamique des placeholders
      let finalMessage = MESSAGE_TEMPLATE;
      
      // On parcourt toutes les clés disponibles dans le CSV pour ce user
      Object.keys(userData).forEach(key => {
          // On crée une Regex globale pour remplacer toutes les occurrences de {Cle}
          // On échappe les caractères spéciaux au cas où
          const regex = new RegExp(`{${key}}`, "g"); 
          finalMessage = finalMessage.replace(regex, userData[key]);
      });

      // Nettoyage optionnel : si un placeholder reste non remplacé (faute de frappe dans le template)
      // Vous pouvez décider de laisser tel quel ou d'alerter.
      if (finalMessage.match(/{.*?}/)) {
           console.warn(`⚠️ Attention : Il reste des placeholders non remplacés dans le message pour ${userId}. Vérifiez les noms.`);
      }

      console.log(`[${i + 1}/${dataLines.length}] Envoi à ${userId}:${JSON.stringify(userData)}...`);
      
      // Décommenter pour voir le message généré sans envoyer
      // console.log("Message prévisualisé :\n", finalMessage); 
        console.log("Mise en cache des membres du groupe...");
            await client.getParticipants("-1001181402251", {});

      try {
            const entity = await client.getEntity(userId);
          
          await client.sendMessage(entity, { message: finalMessage });          console.log(`   ✅ Envoyé !`);
          successCount++;
          await randomSleep();

      } catch (error: any) {
          console.error(`   ❌ Échec : ${error.message || error}`);
          process.exit();
          if (JSON.stringify(error).includes("FLOOD_WAIT") || JSON.stringify(error).includes("PEER_FLOOD")) {
              console.log("🚨 Limite Telegram atteinte. Arrêt.");
              break;
          }
      }
  }

  console.log(`Terminé. Succès : ${successCount}`);
  await client.disconnect();
})();