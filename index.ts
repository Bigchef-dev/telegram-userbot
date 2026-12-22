import { TelegramClient, Api } from "teleproto";
import { StringSession } from "teleproto/sessions";
import * as fs from "fs";
import { config } from "dotenv";

config();
// ---------------- CONFIGURATION ----------------
const apiId = Number(process.env.API_ID); // VOS CREDENTIALS
const apiHash = process.env.API_HASH || "";
const sessionToken = process.env.SESSION_TOKEN; 
// L'ID copié depuis le script précédent (ex: -100123456789)
const TARGET_CHAT_ID = "-1003619737088"; 

// Nom du fichier de sortie
const OUTPUT_FILE = "participants_complet.csv";
// -----------------------------------------------

// Fonction utilitaire pour nettoyer les champs CSV (gère les virgules et guillemets dans les noms)
const escapeCsv = (field: string | undefined | null | number | boolean): string => {
    if (field === undefined || field === null) return "";
    const str = String(field).replace(/"/g, '""'); // Échapper les guillemets doubles
    return `"${str}"`; // Entourer de guillemets
};

// Fonction pour traduire le statut (En ligne, absent, etc.)
const getUserStatus = (user: Api.User): string => {
    if (!user.status) return "Inconnu";
    if (user.status instanceof Api.UserStatusOnline) return `En ligne (expire: ${user.status.expires})`;
    if (user.status instanceof Api.UserStatusOffline) return `Hors ligne (vu: ${user.status.wasOnline})`;
    if (user.status instanceof Api.UserStatusRecently) return "Vu récemment";
    if (user.status instanceof Api.UserStatusLastWeek) return "Vu la semaine dernière";
    if (user.status instanceof Api.UserStatusLastMonth) return "Vu le mois dernier";
    if (user.status instanceof Api.UserStatusEmpty) return "Caché/Vide";
    return "Autre";
};

(async () => {
  console.log("Initialisation du client...");
  
  const client = new TelegramClient(new StringSession(sessionToken), apiId, apiHash, {
    connectionRetries: 5,
  });

  await client.connect();
  console.log("Connecté ! Démarrage de l'extraction...");

  // Préparation du fichier CSV
  const writeStream = fs.createWriteStream(OUTPUT_FILE);
  
  // En-têtes du CSV (Max d'infos)
  const headers = [
    "ID",
    "Username",
    "Prénom",
    "Nom",
    "Téléphone", // Souvent vide à cause de la privacy
    "Bot",
    "Premium",
    "Vérifié",
    "Scam",
    "Fake",
    "Statut",
    "Langue",
    "Restriction" // Si l'utilisateur est restreint
  ];
  
  writeStream.write(headers.join(",") + "\n");

  let count = 0;
  const startTime = Date.now();

  try {
    // iterParticipants gère la pagination (les boucles) automatiquement.
    // Il va chercher les utilisateurs paquet par paquet.
    for await (const user of client.iterParticipants(TARGET_CHAT_ID)) {
        
        // On s'assure que c'est bien un objet User complet
        if (user instanceof Api.User) {
            
            // Préparation de la ligne
            const row = [
                user.id.toString(),
                user.username || "",
                user.firstName || "",
                user.lastName || "",
                user.phone || "", // Rarement disponible sauf si contact mutuel
                user.bot ? "OUI" : "NON",
                user.premium ? "OUI" : "NON",
                user.verified ? "OUI" : "NON",
                user.scam ? "OUI" : "NON",
                user.fake ? "OUI" : "NON",
                getUserStatus(user),
                user.langCode || "",
                user.restricted ? "OUI" : "NON"
            ];

            // Écriture de la ligne formatée CSV
            writeStream.write(row.map(escapeCsv).join(",") + "\n");
            
            count++;
            
            // Log de progression tous les 100 utilisateurs pour montrer que ça tourne
            if (count % 100 === 0) {
                process.stdout.write(`\rUtilisateurs extraits : ${count}`);
            }
        }
    }

    console.log(`\n\n✅ Terminé !`);
    console.log(`Total récupéré : ${count} participants`);
    console.log(`Fichier sauvegardé sous : ${OUTPUT_FILE}`);

  } catch (error) {
    console.error("\n❌ Erreur durant l'extraction :", error);
    
    // Gestion spécifique de l'erreur FloodWait (si on va trop vite sur un énorme groupe)
    if (JSON.stringify(error).includes("FLOOD_WAIT")) {
        console.warn("⚠️  ATTENTION : Telegram demande une pause (FloodWait). Réessayez plus tard.");
    }
  } finally {
    writeStream.end();
    await client.disconnect();
  }
})();