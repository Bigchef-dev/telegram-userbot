FROM node:22-alpine AS build
WORKDIR /app
COPY package.json package-lock.json ./
RUN npm ci
COPY . .
RUN npx prisma generate && npm run build

FROM node:22-alpine AS production
WORKDIR /app
ENV NODE_ENV=production
RUN addgroup -S app && adduser -S app -G app
RUN mkdir -p /app/data && chown app:app /app/data
COPY --from=build --chown=app:app /app/package.json /app/package-lock.json ./
RUN npm ci --omit=dev
COPY --from=build --chown=app:app /app/dist ./dist
COPY --from=build --chown=app:app /app/node_modules/.prisma ./node_modules/.prisma
USER app
CMD ["node", "dist/main.js"]
