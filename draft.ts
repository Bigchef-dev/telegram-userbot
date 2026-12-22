import { TelegramClient, Api } from "teleproto";
import { StringSession } from "teleproto/sessions";
import * as fs from "fs";
import { config } from "dotenv";
config();

// ---------------- CONFIGURATION ----------------
const apiId = Number(process.env.API_ID);
const apiHash = process.env.API_HASH || "";
const sessionToken = process.env.SESSION_TOKEN;

const INPUT_CSV = "global_participants_unique.csv";
const OUTPUT_ERROR_CSV = "echecs_brouillons.csv"; // Le fichier Excel qui sera créé
const ID_COLUMN_NAME = "ID"; 

const MESSAGE_TEMPLATE = `Bonjour {Prénom}, je me permets de t'envoyer un petit message puisqu'il reste jusqu'au 4 février pour s'inscrire sur les listes électorales !
Avec les municipales qui arrivent, c'est important que tous nos sympathisant•es s'inscrivent à Rennes, alors je te mets le lien juste ici : https://www.inscriptionelectorale.service-public.fr/

Si t'es déjà sur les listes ou si t'es pas à Rennes hésite pas à me le dire, et si tu t'inscris pense à me le dire aussi 🫶 (comme ça t'auras plus à recevoir d'autres messages de ma part mdr)`;

const MIN_DELAY_SEC = 2;
const MAX_DELAY_SEC = 5; 
// -----------------------------------------------

const splitCsvLine = (line: string): string[] => {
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

  console.log("Mise en cache des membres du groupe...");
  try {
      await client.getParticipants("-1001181402251", {}); 
  } catch (e) {
      console.warn("⚠️ Impossible de scanner le groupe (IDs seuls risquent d'échouer).");
  }

  const fileContent = fs.readFileSync(INPUT_CSV, "utf-8");
  const lines = fileContent.split("\n").filter(l => l.trim() !== "");

  if (lines.length < 2) process.exit(1);

  const headers = splitCsvLine(lines[0]);
  const idIndex = headers.indexOf(ID_COLUMN_NAME);
  
  if (idIndex === -1) {
      console.error(`❌ Erreur : Colonne ID introuvable.`);
      process.exit(1);
  }

  // --- PRÉPARATION DU CSV D'ERREUR ---
  const failedLines: string[] = [];
  // On ajoute une colonne "Raison de l'erreur" à la fin des entêtes
  failedLines.push([...headers, "Raison de l'erreur"].join(","));
  // -----------------------------------

  const dataLines = lines.slice(1);
  console.log(`Traitement de ${dataLines.length} lignes.\n`);

  let successCount = 0;
  let failCount = 0;

  for (let i = 0; i < dataLines.length; i++) {
      const rawValues = splitCsvLine(dataLines[i]);
      if (rawValues.length !== headers.length) continue;

      const userData: Record<string, string> = {};
      headers.forEach((header, index) => userData[header] = rawValues[index]);

      const userId = userData[ID_COLUMN_NAME];
      const targetUser = userData["Username"] || userId;

      // Cas 1 : Pas d'info utilisateur valide
      if (!targetUser) {
          failCount++;
          const rowString = rawValues.map(v => `"${v}"`).join(",");
          failedLines.push(`${rowString},"ID et Username vides"`);
          continue;
      }

      let finalMessage = MESSAGE_TEMPLATE;
      Object.keys(userData).forEach(key => {
          const regex = new RegExp(`{${key}}`, "g"); 
          finalMessage = finalMessage.replace(regex, userData[key]);
      });

      console.log(`[${i + 1}/${dataLines.length}] Brouillon pour ${targetUser}...`);

      try {
            // 1. On cherche l'utilisateur
            const entity = await client.getEntity(targetUser);
          
            // 2. On tente de sauvegarder le brouillon
            await client.invoke(
                new Api.messages.SaveDraft({
                    peer: entity,         
                    message: finalMessage, 
                    noWebpage: false,      
                })
            );

            // SI ON ARRIVE ICI, C'EST QUE ÇA A MARCHÉ
            console.log(`   ✅ OK !`);
            successCount++;
            await randomSleep();

      } catch (error: any) {
          // SI ON ARRIVE ICI, C'EST QUE ÇA A PLANTÉ
          failCount++;
          const errorMessage = error.message || "Erreur inconnue";
          console.error(`   ❌ Échec : ${errorMessage}`);

          // --- SAUVEGARDE DANS LE CSV D'ERREUR ---
          const rowString = rawValues.map(v => `"${v}"`).join(",");
          // On nettoie le message d'erreur (enlève guillemets et sauts de ligne)
          const cleanError = errorMessage.replace(/"/g, "'").replace(/\n/g, " ");
          
          failedLines.push(`${rowString},"${cleanError}"`);
          // ---------------------------------------

          // Arrêt d'urgence si Telegram nous dit "Stop"
          if (JSON.stringify(error).includes("FLOOD_WAIT")) {
              console.log("🚨 FLOOD_WAIT détecté. Sauvegarde d'urgence et arrêt.");
              fs.writeFileSync(OUTPUT_ERROR_CSV, failedLines.join("\n"));
              process.exit(1);
          }
      }
  }

  // Écriture du fichier final s'il y a eu des erreurs
  if (failedLines.length > 1) {
      fs.writeFileSync(OUTPUT_ERROR_CSV, failedLines.join("\n"));
      console.log(`\n📁 Fichier d'erreurs généré : ${OUTPUT_ERROR_CSV}`);
  } else {
      console.log(`\n✨ Aucune erreur !`);
  }

  console.log(`Terminé. Succès : ${successCount} | Échecs : ${failCount}`);
  await client.disconnect();
})();