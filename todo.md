# TODO

## 1. Définir l'architecture du projet

- [x] Structurer l'application et ses points d'entrée.
- [x] Séparer les commandes, la configuration, la logique Telegram, le stockage et la planification.
- [x] Définir le flux des commandes `.cible`, `.uncible`, `.group` et `.help`. (faire vide, fait un template de commande nestjs)
- [x] Faire une CI docker + github

## 2. Sécuriser la configuration et les données

- [x] Centraliser la configuration via des variables d'environnement.
- [x] Valider `API_ID`, `API_HASH`, la session Telegram et les paramètres obligatoires.
- [x] Éviter les sessions et les données sensibles en dur.
- [x] Compléter `.gitignore` et `.env.example`.

## 3. Implémenter les workflows de commandes

- [ ] Implémenter `.cible`.
- [ ] Implémenter `.uncible`.
- [ ] Implémenter `.group`.
- [ ] Implémenter `.help`.
- [ ] Valider les arguments et fournir des messages d'erreur cohérents.
- [ ] Gérer proprement la connexion et la déconnexion Telegram.
- [ ] Gérer explicitement les erreurs et les limites Telegram.

## 4. Ajouter la persistance et la planification

- [ ] Sauvegarder les options suivies et leurs votants.
- [ ] Gérer les messages, les transferts, les statuts et l'opération `clear`.
- [ ] Rendre la planification résistante aux redémarrages.
- [ ] Prévenir les doublons avec un comportement idempotent.

## 5. Ajouter les tests automatisés

- [ ] Tester le parsing des commandes.
- [ ] Tester la validation de la configuration.
- [ ] Tester les transitions d'état.
- [ ] Tester la planification.
- [ ] Ajouter des mocks de l'API Telegram afin de ne pas utiliser de vrais identifiants.

## 6. Créer une image Docker de production

- [ ] Créer une image reproductible et minimale.
- [ ] Exécuter l'application avec un utilisateur non-root.
- [ ] Fournir la configuration uniquement par variables d'environnement.
- [ ] Définir une commande de démarrage claire.
- [ ] Vérifier le build et le démarrage du conteneur.

## 7. Mettre en place la CI

- [ ] Installer les dépendances depuis le lockfile.
- [ ] Vérifier le formatage, le lint et les types.
- [ ] Exécuter les tests.
- [ ] Vérifier la sécurité des dépendances.
- [ ] Valider la construction Docker.

## 8. Documenter l'utilisation et l'exploitation

- [ ] Documenter l'installation locale.
- [ ] Documenter la création des identifiants Telegram.
- [ ] Documenter la génération et le stockage de la session.
- [ ] Documenter l'utilisation de toutes les commandes.
- [ ] Documenter la persistance et la planification.
- [ ] Documenter le déploiement Docker.
- [ ] Ajouter une section de dépannage et de gestion prudente des données utilisateurs.

## 9. Valider la readiness de production

- [ ] Vérifier le démarrage propre.
- [ ] Tester les redémarrages et la reprise des tâches planifiées.
- [ ] Vérifier les erreurs Telegram et les cas limites.
- [ ] Exécuter la CI complète.
- [ ] Corriger uniquement les problèmes liés à cette mise en place.
