// Whether something (a dialog a card opened, a link's confirmation) lies over the hands-free
// sheet (HandsFreeSheet.tsx): its request cards answer nothing meanwhile, and arm afresh
// once it is gone. Its own module, so the cards read it without importing the sheet.
import { createContext, useContext } from "react";

export const SheetCovered = createContext(false);

export const useSheetCovered = () => useContext(SheetCovered);
