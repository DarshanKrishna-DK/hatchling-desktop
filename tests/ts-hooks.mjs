// Lets Node run the app's TypeScript as it is: imports without an extension resolve to ".ts".
// Node strips the types itself. Used only by the tests (node --import ./tests/ts-hooks.mjs).
import { registerHooks } from "node:module";

registerHooks({
  resolve(specifier, context, nextResolve) {
    try {
      return nextResolve(specifier, context);
    } catch (err) {
      if (specifier.startsWith(".") && !/\.[a-z]+$/i.test(specifier)) return nextResolve(`${specifier}.ts`, context);
      throw err;
    }
  },
});
