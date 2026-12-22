Voici les diagrammes d'états Mermaid modélisant les différents cycles de vie présents dans votre code : le statut des options (`OptionStatus`), le statut des abonnements (`Subscription`) et le statut des envois (`Delivery`).

### 1. Cycle de vie de `OptionStatus`

Basé sur l'énumération définie au début du fichier.

```mermaid
stateDiagram-v2
    [*] --> EN_ATTENTE
    EN_ATTENTE --> SCHEDULED : .rappel 
    EN_ATTENTE --> EN_COURS : .rappel send
    SCHEDULED --> EN_COURS :  
    EN_COURS --> FERME : 
    FERME --> [*]

```

### 2. Cycle de vie de `Subscription` (Abonnement)

Basé sur les méthodes `ensureSubscriber`, `syncVoters`, `unsubscribe` et `markOptOut`.

```mermaid
stateDiagram-v2
    [*] --> ACTIVE : ensureSubscriber() (Création)
    
    ACTIVE --> UNSUBSCRIBED : unsubscribe() (Via syncVoters)
    UNSUBSCRIBED --> ACTIVE : ensureSubscriber() (Réactivation)
    
    ACTIVE --> OPT_OUT : markOptOut()
    OPT_OUT --> [*]

```

### 3. Cycle de vie d'une `Delivery` (Livraison/Message)

Basé sur les méthodes d'annulation et de désinscription (`cancelActive`, `unsubscribe`, `markOptOut`).

```mermaid
stateDiagram-v2
    [*] --> SCHEDULED
    
    state "Statuts Actifs (ACTIVE_DELIVERY_STATUSES)" as Actifs {
        SCHEDULED
    }

    SCHEDULED --> CANCELLED : cancelActive() / markOptOut()
    SCHEDULED --> UNSUBSCRIBED : unsubscribe() (Annulation de l'envoi en cours)
    
    DONE --> DONE_UNSUBSCRIBED : unsubscribe() (Mise à jour du dernier envoi terminé)
    
    CANCELLED --> [*]
    UNSUBSCRIBED --> [*]
    DONE_UNSUBSCRIBED --> [*]

```