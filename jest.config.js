module.exports = {
  roots: ['<rootDir>/test', '<rootDir>/src'],
  transform: { '^.+\\.tsx?$': ['ts-jest', { tsconfig: 'tsconfig.json' }] },
  testEnvironment: 'node',
};
